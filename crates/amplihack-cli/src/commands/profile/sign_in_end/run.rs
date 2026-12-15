//! One run of `claude auth status` for a login's sign-in end time, under
//! the probe sandbox and timeout, without the credential variables, and
//! why a run gave no end time.

use super::super::name::ProfileName;
use super::super::run;
use super::super::store::ProfileStore;
use super::super::usage_cmd::{ENV_CREDENTIAL_VARS, RunFault, run_for_stdout};
use super::super::usage_direct::{self, EndedRefresh, Endpoints};
use super::{ARGS, Claude, Marker, Place, SignInEnd, login_file, parse_end};
use crate::binary_finder::BinaryInfo;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// Why a run gave no end time. It is kept with the result, logged once
/// when the run gives it, and shown beside `unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Cause {
    /// No `claude` was found.
    NotFound,
    /// The command could not be built (a refused profile folder).
    NotBuilt,
    /// `claude auth status` could not be started or read.
    NotRun,
    /// It exited non-zero.
    Exited,
    /// Fixed categories from bounded output. Raw process output is never kept.
    ExitedNotSignedIn,
    ExitedExpired,
    ExitedPermission,
    ExitedConnection,
    /// It ran past the probe timeout.
    TimedOut,
    /// Its output was not JSON with a `loginExpiresAt` time.
    Unparsed,
}

impl Cause {
    /// Extra nonzero-exit detail. The shared cache keeps the original
    /// `exited` cause so older running rotators can still read every entry.
    pub(super) fn exit_detail(self) -> Option<Self> {
        match self {
            Self::ExitedNotSignedIn
            | Self::ExitedExpired
            | Self::ExitedPermission
            | Self::ExitedConnection => Some(self),
            _ => None,
        }
    }

    /// The words shown beside `unknown` and in the stderr line.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::NotFound => "claude not found",
            Self::NotBuilt => "command not built",
            Self::NotRun => "claude auth status did not run",
            Self::Exited => "claude auth status exited non-zero",
            Self::ExitedNotSignedIn => "claude auth status exited non-zero: not signed in",
            Self::ExitedExpired => "claude auth status exited non-zero: sign-in expired",
            Self::ExitedPermission => "claude auth status exited non-zero: permission denied",
            Self::ExitedConnection => "claude auth status exited non-zero: connection failed",
            Self::TimedOut => "claude auth status timed out",
            Self::Unparsed => "no loginExpiresAt in the output",
        }
    }

    /// Recognize a small set of explanations, emitting only fixed text.
    /// This is a diagnostic, never evidence authorizing login recovery.
    fn exited(stdout: &str, stderr: &str) -> Self {
        const BOUND: usize = 4096;
        for stream in [stderr, stdout] {
            let end = stream.floor_char_boundary(stream.len().min(BOUND));
            let text = stream[..end].to_ascii_lowercase();
            if text.contains("sign-in expired")
                || text.contains("login expired")
                || text.contains("login has expired")
            {
                return Self::ExitedExpired;
            }
            if text.contains("not logged in")
                || text.contains("not signed in")
                || serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .is_some_and(|v| v.get("loggedin").and_then(|v| v.as_bool()) == Some(false))
            {
                return Self::ExitedNotSignedIn;
            }
            if text.contains("permission denied") {
                return Self::ExitedPermission;
            }
            if text.contains("connection refused")
                || text.contains("could not resolve host")
                || text.contains("network is unreachable")
                || text.contains("fetch failed")
            {
                return Self::ExitedConnection;
            }
        }
        Self::Exited
    }
}

/// One run: the marker the result is kept against (`None`: nothing to
/// keep), the end time, and why there is none.
pub(super) struct Read {
    pub(super) marker: Option<Marker>,
    pub(super) end: Option<i64>,
    pub(super) cause: Option<Cause>,
}

impl Read {
    /// What the run gave, without the marker.
    pub(super) fn known(&self) -> SignInEnd {
        SignInEnd {
            end: self.end,
            cause: self.cause,
        }
    }

    const NOTHING: Self = Self {
        marker: None,
        end: None,
        cause: None,
    };

    fn failed(name: &ProfileName, marker: Marker, cause: Cause) -> Self {
        // Logged when the run gives it: once for each login and change of
        // its login file, since a kept failure is not run again by a cycle.
        // The cause only, never any output of `claude`.
        eprintln!(
            "sign-in end time of profile {name} unknown: {}",
            cause.text()
        );
        Self {
            marker: Some(marker),
            end: None,
            cause: Some(cause),
        }
    }
}

/// The usage read's clock, so the ended-login check here and in the usage
/// read agree.
fn usage_now_ms() -> i64 {
    Endpoints::from_env().0.usage_now_ms()
}

pub(super) fn read_with(
    claude: &Claude,
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
    place: Place,
    timeout: Duration,
) -> Read {
    // The file may change while `claude` runs; the result is kept against
    // the marker taken before, so a change runs it again.
    let file = login_file(store, home, name, place);
    let Some(marker) = Marker::of(&file) else {
        return Read::NOTHING;
    };
    // Issue #3854: a `claude` started for a login whose refresh token is
    // past its recorded time limit tries a refresh of its own when its
    // access token has expired or is within `REFRESH_MARGIN_SECS` of expiry,
    // fails and empties the login file. Nothing runs for it and nothing is
    // kept: its end stays unknown. An access token with longer to run is
    // read as before, since `claude` does not refresh it.
    let refresh_due = file.parent().is_some_and(|dir| {
        matches!(
            usage_direct::ended_refresh(dir, usage_now_ms()),
            Some(EndedRefresh::Ended | EndedRefresh::Due)
        )
    });
    if refresh_due {
        return Read::NOTHING;
    }
    let binary = match claude {
        Claude::CacheOnly => return Read::NOTHING,
        Claude::Host => match run::resolve_claude_binary() {
            Ok(b) => b.path,
            Err(_) => return Read::failed(name, marker, Cause::NotFound),
        },
        Claude::At(p) => p.clone(),
    };
    let binary = BinaryInfo {
        name: "claude".into(),
        path: binary,
        version: None,
    };
    let args = ARGS.map(String::from);
    let cmd = match place {
        Place::Parked => run::build_profile_command(&binary, store, name, &args),
        Place::Live => run::build_default_dir_command(&binary, store, name, &args),
    };
    let Ok(mut cmd) = cmd else {
        return Read::failed(name, marker, Cause::NotBuilt);
    };
    for var in ENV_CREDENTIAL_VARS {
        cmd.env_remove(var);
    }
    let out = match run_for_stdout(cmd, home, timeout) {
        Ok(out) => out,
        Err(RunFault::TimedOut) => return Read::failed(name, marker, Cause::TimedOut),
        Err(RunFault::Exited { stdout, stderr }) => {
            return Read::failed(name, marker, Cause::exited(&stdout, &stderr));
        }
        Err(RunFault::NotRun) => return Read::failed(name, marker, Cause::NotRun),
    };
    match parse_end(&out) {
        Some(end) => Read {
            marker: Some(marker),
            end: Some(end),
            cause: None,
        },
        None => Read::failed(name, marker, Cause::Unparsed),
    }
}
