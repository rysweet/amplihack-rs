use super::super::codex_plugin;
use super::helpers::{create_exe_stub, create_source_repo};
use crate::test_support::{EnvGuard, home_env_lock};
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

/// Change a packaged skill so the next install is a real upgrade, not a no-op.
fn make_source_newer(source: &std::path::Path) {
    fs::write(
        source.join("amplifier-bundle/skills/marker.txt"),
        "upgraded\n",
    )
    .unwrap();
}

#[test]
fn failed_upgrade_restores_package_ledger_and_hooks() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source");
    create_source_repo(&source);
    let bin = home.join("bin");
    let binary = create_exe_stub(&bin, "codex");
    let hooks = create_exe_stub(&bin, "amplihack-hooks");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let _env = EnvGuard::set([
        ("HOME", home.to_str().unwrap()),
        ("CODEX_HOME", home.join(".codex").to_str().unwrap()),
        ("PATH", &path),
        ("AMPLIHACK_CODEX_BINARY_PATH", binary.to_str().unwrap()),
        ("AMPLIHACK_AGENT_BINARY", "codex"),
    ]);
    codex_plugin::install(&source, &hooks).unwrap();
    make_source_newer(&source);
    let ledger = home.join(".amplihack/codex/ownership.json");
    let before = fs::read(&ledger).unwrap();
    // Recovery must preserve source bytes, including user formatting, rather
    // than merely reconstructing an equivalent JSON value.
    let hooks_path = home.join(".codex/hooks.json");
    let hooks_value: serde_json::Value =
        serde_json::from_slice(&fs::read(&hooks_path).unwrap()).unwrap();
    let formatted = format!(
        "\n{}\n\n",
        serde_json::to_string_pretty(&hooks_value).unwrap()
    );
    fs::write(&hooks_path, formatted).unwrap();
    let before_hooks = fs::read(&hooks_path).unwrap();
    let package = home.join(".amplihack/codex/market/plugin");
    let before_package = fs::read(package.join("plugin.json")).unwrap();
    let before_skill = fs::read(package.join("skills/marker.txt")).unwrap();
    let script = fs::read_to_string(&binary).unwrap();
    fs::write(
        &binary,
        script.replace(
            "'plugin marketplace add')",
            "'plugin marketplace add') exit 17;;\n  'never')",
        ),
    )
    .unwrap();
    assert!(codex_plugin::install(&source, &hooks).is_err());
    assert_eq!(fs::read(&ledger).unwrap(), before);
    assert_eq!(
        fs::read(home.join(".codex/hooks.json")).unwrap(),
        before_hooks
    );
    assert_eq!(
        fs::read(package.join("plugin.json")).unwrap(),
        before_package
    );
    assert_eq!(
        fs::read(package.join("skills/marker.txt")).unwrap(),
        before_skill
    );
    assert!(!home.join(".amplihack/codex/pending.json").exists());
    // Simulate interruption after replacing the package, before committing its ledger.
    let root = home.join(".amplihack/codex");
    fs::rename(&package, root.join("previous-package")).unwrap();
    fs::create_dir(&package).unwrap();
    fs::write(package.join("plugin.json"), "interrupted replacement").unwrap();
    let pending = json!({"schema_version":1,"codex_home":home.join(".codex"),"transaction":"interrupted", "installed":true, "had_package":true,
        "config":fs::read(home.join(".codex/config.toml")).ok(),
        "hooks":serde_json::from_slice::<serde_json::Value>(&before_hooks).unwrap(),
        "ledger":serde_json::from_slice::<serde_json::Value>(&before).unwrap(),
        "marketplace":serde_json::from_slice::<serde_json::Value>(&fs::read(root.join("market/.agents/plugins/marketplace.json")).unwrap()).unwrap()});
    fs::write(
        root.join("pending.json"),
        serde_json::to_vec(&pending).unwrap(),
    )
    .unwrap();
    fs::remove_dir_all(source.join("amplifier-bundle/skills")).unwrap();
    assert!(codex_plugin::install(&source, &hooks).is_err());
    // Legacy journals cannot prove ownership of the interrupted replacement.
    assert_eq!(
        fs::read(package.join("plugin.json")).unwrap(),
        b"interrupted replacement"
    );
    assert_eq!(
        fs::read(root.join("previous-package/plugin.json")).unwrap(),
        before_package
    );
    assert_eq!(
        fs::read(root.join("previous-package/skills/marker.txt")).unwrap(),
        before_skill
    );
    assert!(root.join("pending.json").exists());
}

#[test]
fn identical_unowned_hook_failed_retry_and_uninstall_preserve_foreign_hook() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("source");
    create_source_repo(&source);
    let bin = home.join("bin");
    let binary = create_exe_stub(&bin, "codex");
    let hooks = create_exe_stub(&bin, "amplihack-hooks");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let codex_home = home.join(".codex");
    fs::create_dir(&codex_home).unwrap();
    let foreign = json!({"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":format!("'{}' pre-tool-use",home.join(".amplihack/codex/market/plugin/bin/hook").display())}]}]}});
    let hooks_path = codex_home.join("hooks.json");
    fs::write(&hooks_path, serde_json::to_vec(&foreign).unwrap()).unwrap();
    let _env = EnvGuard::set([
        ("HOME", home.to_str().unwrap()),
        ("CODEX_HOME", codex_home.to_str().unwrap()),
        ("PATH", &path),
        ("AMPLIHACK_CODEX_BINARY_PATH", binary.to_str().unwrap()),
        ("AMPLIHACK_AGENT_BINARY", "codex"),
    ]);
    for _ in 0..2 {
        assert!(codex_plugin::install(&source, &hooks).is_err());
    }
    codex_plugin::uninstall().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(hooks_path).unwrap()).unwrap(),
        foreign
    );
    assert!(!home.join(".amplihack/codex/ownership.json").exists());
}

#[test]
fn unsupported_optional_codex_skips_without_persistent_writes() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("codex");
    fs::write(
        &bin,
        "#!/bin/sh\nprintf '\x1b[31mtoken-secret-canary' >&2\nexit 2\n",
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let _env = EnvGuard::set([
        ("HOME", dir.path().to_str().unwrap()),
        ("CODEX_HOME", dir.path().join(".codex").to_str().unwrap()),
        ("AMPLIHACK_CODEX_BINARY_PATH", bin.to_str().unwrap()),
        ("PATH", dir.path().to_str().unwrap()),
        ("AMPLIHACK_AGENT_BINARY", "claude"),
    ]);
    assert!(!codex_plugin::install(dir.path(), &bin).unwrap());
    assert!(!dir.path().join(".amplihack/codex").exists());
    unsafe {
        std::env::set_var("AMPLIHACK_AGENT_BINARY", "codex");
    }
    let error = codex_plugin::install(dir.path(), &bin)
        .unwrap_err()
        .to_string();
    assert!(!error.contains("token-secret-canary"));
    assert!(!dir.path().join(".amplihack/codex").exists());
}

#[test]
fn hook_and_ledger_write_failures_retain_recovery_until_retry() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for relative in [".codex/hooks.json", ".amplihack/codex/ownership.json"] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let source = home.join("source");
        create_source_repo(&source);
        let bin = home.join("bin");
        let binary = create_exe_stub(&bin, "codex");
        let hooks = create_exe_stub(&bin, "amplihack-hooks");
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let _env = EnvGuard::set([
            ("HOME", home.to_str().unwrap()),
            ("CODEX_HOME", home.join(".codex").to_str().unwrap()),
            ("PATH", &path),
            ("AMPLIHACK_CODEX_BINARY_PATH", binary.to_str().unwrap()),
            ("CODEX_BINARY_PATH", ""),
            ("AMPLIHACK_AGENT_BINARY", "codex"),
        ]);
        codex_plugin::install(&source, &hooks).unwrap();
        make_source_newer(&source);
        let script = fs::read_to_string(&binary).unwrap();
        // Inject a filesystem write failure from the native subprocess after preflight.
        let fault = format!(
            "'plugin marketplace add') mv \"$HOME/{relative}\" \"$HOME/{relative}.saved\"; mkdir \"$HOME/{relative}\";"
        );
        fs::write(&binary, script.replace("'plugin marketplace add')", &fault)).unwrap();
        assert!(codex_plugin::install(&source, &hooks).is_err());
        assert!(home.join(".amplihack/codex/pending.json").exists());
        assert!(
            home.join(".amplihack/codex/market/plugin/plugin.json")
                .exists()
        );
        fs::remove_dir(home.join(relative)).unwrap();
        fs::rename(home.join(format!("{relative}.saved")), home.join(relative)).unwrap();
        fs::write(&binary, script).unwrap();
        codex_plugin::install(&source, &hooks).unwrap();
        assert!(!home.join(".amplihack/codex/pending.json").exists());
    }
}

#[test]
fn existing_framework_reconciles_native_resources_when_codex_arrives() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    fs::create_dir_all(home.join(".amplihack")).unwrap();
    fs::write(
        home.join(".amplihack/config.toml"),
        "[lists]\nset = 'all'\n",
    )
    .unwrap();
    let source = home.join("source");
    create_source_repo(&source);
    let bin = home.join("bin");
    create_exe_stub(&bin, "amplihack-hooks");
    create_exe_stub(&bin, "recipe-runner-rs");
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let _env = EnvGuard::set([
        ("HOME", home.to_str().unwrap()),
        ("CODEX_HOME", home.join(".codex").to_str().unwrap()),
        ("PATH", &path),
        ("AMPLIHACK_AGENT_BINARY", "claude"),
        ("AMPLIHACK_CODEX_BINARY_PATH", ""),
        ("CODEX_BINARY_PATH", ""),
    ]);
    // The plugin's skills are staged from AMPLIHACK_HOME when it is set. An
    // amplihack session exports one, and its skill count is not this
    // fixture's, so the test must not inherit it.
    let _home = EnvGuard::unset(["AMPLIHACK_HOME"]);
    super::super::local_install(&source, None).unwrap();
    assert!(!home.join(".amplihack/codex/ownership.json").exists());
    let codex = create_exe_stub(&bin, "codex");
    // Explicit executable outside PATH must own native registration too.
    let explicit = home.join("selected-codex");
    fs::rename(codex, &explicit).unwrap();
    fs::rename(
        bin.join("codex-code-mode-host"),
        home.join("codex-code-mode-host"),
    )
    .unwrap();
    unsafe {
        std::env::set_var("AMPLIHACK_CODEX_BINARY_PATH", &explicit);
    }
    crate::freshness::with_provider("codex", super::super::ensure_framework_installed).unwrap();
    assert!(home.join(".amplihack/codex/ownership.json").is_file());
    assert!(explicit.with_extension("installed").exists());
    let skills = home.join(".amplihack/codex/market/plugin/skills");
    // #3195: the 23 `-analyst` skills are left out of the Codex package, so
    // the floor is the earlier 196 less those 23. #3220 adds
    // `skill-and-agents-directory`, which the package copies with no new code.
    // #3291 removes five skills, five commands and two agent files, and the
    // floor is the count measured after that. #3343 folds two near-duplicate
    // skills into the skills they duplicate, and the floor is the count
    // measured after that. #3345 removes three agent files, which lowers it
    // by three. #3365 removes four skills and the `collaboration` folder,
    // which the package copied, so the floor is the count measured after
    // that, five lower. #3380 removes five more skills. #3384 removes one
    // skill and one agent-derived entry. #3385 folds knowledge extraction into
    // session-learning and removes one more. #3388 folds two more skills into
    // code-philosophy. #3288 removes four slash commands, each of which
    // supplied a generated skill. Fresh staging with `all` measured 151
    // entries on main and 147 on the merged tree after those removals.
    let names = fs::read_dir(skills)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    assert!(names.len() >= 147, "{} packaged skills", names.len());
    assert!(
        names
            .iter()
            .any(|name| name == "skill-and-agents-directory"),
        "the directory skill must reach the Codex package"
    );
    assert!(!names.iter().any(|name| name.ends_with("-analyst")));
    let hooks: serde_json::Value =
        serde_json::from_slice(&fs::read(home.join(".codex/hooks.json")).unwrap()).unwrap();
    assert!(hooks["hooks"]["PreToolUse"].is_array());
}

#[test]
fn interrupted_native_install_preserves_foreign_edits_and_all_recovery_evidence() {
    if crate::test_support::isolated_install_test() {
        return;
    }

    let _lock = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for relative in [
        ".codex/config.toml",
        ".codex/hooks.json",
        ".amplihack/codex/market/plugin/plugin.json",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let source = home.join("source");
        create_source_repo(&source);
        let bin = home.join("bin");
        let binary = create_exe_stub(&bin, "codex");
        let hooks = create_exe_stub(&bin, "amplihack-hooks");
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let _env = EnvGuard::set([
            ("HOME", home.to_str().unwrap()),
            ("CODEX_HOME", home.join(".codex").to_str().unwrap()),
            ("PATH", &path),
            ("AMPLIHACK_CODEX_BINARY_PATH", binary.to_str().unwrap()),
            ("AMPLIHACK_AGENT_BINARY", "codex"),
        ]);
        codex_plugin::install(&source, &hooks).unwrap();
        make_source_newer(&source);
        let script = fs::read_to_string(&binary).unwrap();
        let fault = format!(
            "'plugin marketplace add') printf 'foreign exact bytes' > \"$HOME/{relative}\"; exit 17;;\n 'never')"
        );
        fs::write(&binary, script.replace("'plugin marketplace add')", &fault)).unwrap();
        let error = codex_plugin::install(&source, &hooks).unwrap_err();
        assert!(format!("{error:#}").contains("retained"), "{error:#}");
        let root = home.join(".amplihack/codex");
        let journal = fs::read(root.join("pending.json")).unwrap();
        assert_eq!(
            fs::read(home.join(relative)).unwrap(),
            b"foreign exact bytes"
        );
        assert!(root.join("previous-package").exists());
        assert!(codex_plugin::install(&source, &hooks).is_err());
        assert_eq!(
            fs::read(home.join(relative)).unwrap(),
            b"foreign exact bytes"
        );
        assert_eq!(fs::read(root.join("pending.json")).unwrap(), journal);
        assert!(root.join("previous-package").exists());
    }
}
