//! DockerManager — image building and container execution.

use anyhow::{Context, Result};
use std::env;
#[cfg(target_os = "linux")]
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{
    DEFAULT_IMAGE_NAME, DockerDetector, EXTRA_HOOKS_LABEL, EXTRA_HOOKS_REVISION,
    LITELLM_ROUTING_LABEL, LITELLM_ROUTING_REVISION, VERSION_LABEL, docker_setup_command,
    helpers::{forwarded_env_vars, is_secret_env_key},
};
use crate::commands::launch::hook_settings::{EXTRA_HOOKS_FILE_ENV, append_launch_notice};
use crate::commands::profile::limit_wait::{RECIPE_LOG_ENV, RECIPE_LOG_RELAY_ENV};
use crate::util::{run_with_timeout, run_with_timeout_described};

const DOCKER_BUILD_TIMEOUT: Duration = Duration::from_secs(600);
const DOCKER_RUN_TIMEOUT: Duration = Duration::from_secs(3600);
const CONTAINER_HOOKS_FILE: &str = "/run/amplihack-extra-hooks.json";
const CONTAINER_LAUNCH_NOTICES: &str = "/run/amplihack-launch-notices";
const LAUNCH_NOTICE_LIMIT: u64 = 4096;

pub(super) struct HookMounts<'a> {
    settings: &'a str,
    notices: &'a str,
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(unix)]
fn nix_uid() -> u32 {
    // SAFETY: libc getter has no preconditions.
    unsafe { libc::geteuid() }
}

#[cfg(unix)]
fn nix_gid() -> u32 {
    // SAFETY: libc getter has no preconditions.
    unsafe { libc::getegid() }
}

#[derive(Debug, Clone)]
pub(crate) struct DockerManager {
    project_root: PathBuf,
    image_name: &'static str,
    detector: DockerDetector,
}

impl Default for DockerManager {
    fn default() -> Self {
        Self {
            project_root: workspace_root(),
            image_name: DEFAULT_IMAGE_NAME,
            detector: DockerDetector,
        }
    }
}

impl DockerManager {
    #[cfg(test)]
    pub(crate) fn new_for_tests(project_root: PathBuf) -> Self {
        Self {
            project_root,
            image_name: DEFAULT_IMAGE_NAME,
            detector: DockerDetector,
        }
    }

    pub(crate) fn run_command(
        &self,
        amplihack_args: &[String],
        cwd: &Path,
        extra_hooks: Option<&Path>,
    ) -> Result<i32> {
        validate_docker_gateway_env()?;
        if !self.detector.is_running() {
            eprintln!("Docker is not running.");
            return Ok(1);
        }

        if !self.build_image(extra_hooks.is_some())? {
            eprintln!("Failed to build Docker image.");
            return Ok(1);
        }
        if amplihack_utils::litellm_proxy::proxy_requested()
            && !self.detector.image_supports_litellm(self.image_name)
        {
            anyhow::bail!(
                "the Docker image does not declare LiteLLM routing support for amplihack {}; provide an image built from this amplihack version with the required routing labels, or launch the agent outside Docker",
                crate::VERSION
            );
        }
        let notice_file = extra_hooks
            .map(|_| tempfile::NamedTempFile::new())
            .transpose()
            .context("failed to stage Docker launch notices")?;
        let mounts = extra_hooks
            .zip(notice_file.as_ref())
            .map(|(settings, notices)| -> Result<_> {
                Ok(HookMounts {
                    settings: settings
                        .to_str()
                        .context("extra hooks mount path must be UTF-8")?,
                    notices: notices
                        .path()
                        .to_str()
                        .context("launch notice mount path must be UTF-8")?,
                })
            })
            .transpose()?;
        let run_args = self.build_run_args(cwd, amplihack_args, env::vars_os(), mounts);
        let mut command = Command::new("docker");
        command.args(&run_args);
        amplihack_utils::litellm_proxy::scrub_inference_environment(&mut command);
        command.envs(
            forwarded_env_vars(env::vars_os())
                .into_iter()
                .filter(|(key, _)| is_secret_env_key(key)),
        );
        let status = run_with_timeout_described(command, DOCKER_RUN_TIMEOUT, "docker run");
        if let Some(file) = notice_file {
            // The inner launcher writes after spawning the agent. The same
            // record survives a successful run or a later failure of the agent.
            let mut notices = String::new();
            match file
                .as_file()
                .take(LAUNCH_NOTICE_LIMIT + 1)
                .read_to_string(&mut notices)
            {
                Ok(bytes) if bytes as u64 <= LAUNCH_NOTICE_LIMIT => {
                    for line in notices.lines() {
                        append_launch_notice(line);
                    }
                }
                Ok(_) => eprintln!("amplihack: Docker launch notices exceeded the size limit"),
                Err(error) => {
                    eprintln!("amplihack: could not read Docker launch notices ({error})")
                }
            }
        }
        Ok(status
            .context("failed to execute docker run")?
            .code()
            .unwrap_or(1))
    }

    fn build_image(&self, extra_hooks_required: bool) -> Result<bool> {
        let image_exists = self.detector.check_image_exists(self.image_name);
        let routing_requested = amplihack_utils::litellm_proxy::proxy_requested();
        let routing_compatible = image_exists
            && routing_requested
            && self.detector.image_supports_litellm(self.image_name);
        if existing_image_is_usable(image_exists, routing_requested, routing_compatible)
            && (!extra_hooks_required || self.detector.image_supports_extra_hooks(self.image_name))
        {
            return Ok(true);
        }
        if image_exists {
            println!(
                "Rebuilding incompatible Docker image for amplihack {}: {}",
                crate::VERSION,
                self.image_name
            );
        }

        let dockerfile = self.project_root.join("Dockerfile");
        let upgrade_context;
        let build_args = if dockerfile.is_file() {
            self.build_image_args(&dockerfile)
        } else if image_exists {
            let (context, platform) = self.prepare_upgrade_context()?;
            upgrade_context = context;
            let mut args = self.build_image_args(&upgrade_context.path().join("Dockerfile"));
            args.insert(1, format!("--platform={platform}"));
            args
        } else {
            eprintln!("Dockerfile not found at {}", dockerfile.display());
            return Ok(false);
        };

        println!("Building Docker image: {}", self.image_name);
        let mut command = docker_setup_command();
        command.args(build_args);
        let status = run_with_timeout(command, DOCKER_BUILD_TIMEOUT)
            .context("failed to execute docker build")?;
        if !status.success() {
            eprintln!("Docker build failed.");
            return Ok(false);
        }
        if extra_hooks_required && !self.detector.image_supports_extra_hooks(self.image_name) {
            anyhow::bail!(
                "the Docker image does not declare extra launch hooks support for amplihack {}; provide a compatible image or launch the agent outside Docker",
                crate::VERSION
            );
        }

        println!("Successfully built Docker image: {}", self.image_name);
        Ok(true)
    }

    #[cfg(not(target_os = "linux"))]
    fn prepare_upgrade_context(&self) -> Result<(tempfile::TempDir, String)> {
        anyhow::bail!(
            "cannot upgrade Docker image {} with a launcher built for {}; provide a compatible Linux image for amplihack {}",
            self.image_name,
            env::consts::OS,
            crate::VERSION
        )
    }

    #[cfg(target_os = "linux")]
    fn prepare_upgrade_context(&self) -> Result<(tempfile::TempDir, String)> {
        use std::os::unix::fs::PermissionsExt;

        let architecture = match env::consts::ARCH {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            arch => arch,
        };
        let platform = self.detector.image_platform(self.image_name)?;
        anyhow::ensure!(
            platform == format!("linux/{architecture}"),
            "cannot upgrade Docker image {} for {platform} with a linux/{architecture} launcher; provide a compatible image for amplihack {}",
            self.image_name,
            crate::VERSION
        );
        let context = tempfile::tempdir().context("failed to create Docker upgrade context")?;
        let executable =
            env::current_exe().context("failed to locate the running amplihack executable")?;
        let staged = context.path().join("amplihack");
        fs::copy(&executable, &staged).with_context(|| {
            format!(
                "failed to stage {} for Docker image upgrade",
                executable.display()
            )
        })?;
        fs::set_permissions(staged, fs::Permissions::from_mode(0o755))
            .context("failed to make the Docker launcher executable")?;
        fs::write(
            context.path().join("Dockerfile"),
            format!(
                "FROM {}\nCOPY amplihack /usr/local/bin/amplihack\nRUN [\"/usr/local/bin/amplihack\", \"--version\"]\n",
                self.image_name
            ),
        )
        .context("failed to write Docker upgrade definition")?;
        Ok((context, platform))
    }

    pub(crate) fn build_image_args(&self, dockerfile: &Path) -> Vec<String> {
        let build_context = dockerfile.parent().unwrap_or(&self.project_root);
        vec![
            "build".to_string(),
            "-t".to_string(),
            self.image_name.to_string(),
            "--label".to_string(),
            format!("{LITELLM_ROUTING_LABEL}={LITELLM_ROUTING_REVISION}"),
            "--label".to_string(),
            format!("{EXTRA_HOOKS_LABEL}={EXTRA_HOOKS_REVISION}"),
            "--label".to_string(),
            format!("{VERSION_LABEL}={}", crate::VERSION),
            "-f".to_string(),
            dockerfile.display().to_string(),
            build_context.display().to_string(),
        ]
    }

    pub(super) fn build_run_args<I, K, V>(
        &self,
        cwd: &Path,
        amplihack_args: &[String],
        env_vars: I,
        hook_mounts: Option<HookMounts<'_>>,
    ) -> Vec<String>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<std::ffi::OsString>,
        V: Into<std::ffi::OsString>,
    {
        let workspace_dir = cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf());
        let mut args = vec![
            "run".to_string(),
            "--rm".to_string(),
            "--interactive".to_string(),
        ];
        if std::io::stdin().is_terminal() {
            args.push("--tty".to_string());
        }
        args.extend([
            "--security-opt".to_string(),
            "no-new-privileges".to_string(),
            "--memory".to_string(),
            "4g".to_string(),
            "--cpus".to_string(),
            "2".to_string(),
        ]);
        #[cfg(unix)]
        {
            args.extend(["--user".to_string(), format!("{}:{}", nix_uid(), nix_gid())]);
        }
        args.extend([
            "-v".to_string(),
            format!("{}:/workspace", workspace_dir.display()),
            "-w".to_string(),
            "/workspace".to_string(),
        ]);
        if let Some(mounts) = &hook_mounts {
            args.extend([
                "--mount".to_string(),
                bind_mount(mounts.settings, CONTAINER_HOOKS_FILE, ",readonly"),
                "-e".to_string(),
                format!("{EXTRA_HOOKS_FILE_ENV}={CONTAINER_HOOKS_FILE}"),
                "--mount".to_string(),
                bind_mount(mounts.notices, CONTAINER_LAUNCH_NOTICES, ""),
                "-e".to_string(),
                format!("{RECIPE_LOG_RELAY_ENV}={CONTAINER_LAUNCH_NOTICES}"),
            ]);
        }
        let forwarded = forwarded_env_vars(env_vars);
        let extras_configured =
            hook_mounts.is_some() || forwarded.contains_key(EXTRA_HOOKS_FILE_ENV);
        for (key, value) in forwarded {
            if key == EXTRA_HOOKS_FILE_ENV
                || key == RECIPE_LOG_RELAY_ENV
                || (extras_configured && key == RECIPE_LOG_ENV)
            {
                continue;
            }
            let assignment = if is_secret_env_key(&key) {
                key
            } else {
                format!("{key}={value}")
            };
            args.extend(["-e".to_string(), assignment]);
        }

        args.push(self.image_name.to_string());
        args.extend(amplihack_args.iter().cloned());
        args
    }
}

fn bind_mount(source: &str, target: &str, access: &str) -> String {
    // Docker parses --mount as CSV, including paths containing commas.
    let source = source.replace('"', "\"\"");
    format!("type=bind,\"source={source}\",target={target}{access}")
}

pub(super) fn existing_image_is_usable(
    image_exists: bool,
    routing_requested: bool,
    routing_compatible: bool,
) -> bool {
    image_exists && (!routing_requested || routing_compatible)
}

pub(super) fn validate_docker_gateway_env() -> Result<()> {
    if env::var(amplihack_utils::litellm_proxy::ENDPOINT_ENV)
        .is_ok_and(|endpoint| amplihack_utils::litellm_proxy::endpoint_is_loopback(&endpoint))
    {
        anyhow::bail!(
            "the Docker launcher cannot safely reach a host-loopback LiteLLM gateway without exposing all host services; use a reachable HTTPS gateway or launch the agent outside Docker"
        );
    }
    Ok(())
}
