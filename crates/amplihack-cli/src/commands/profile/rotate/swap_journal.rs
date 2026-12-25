//! Durable transaction and preflight-lock state. Older journals remain readable.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Owned locks are journalled; no login movement is authorized yet.
    Checking,
    J0,
    S1,
    S2,
    S3,
    S4,
    Inconsistent,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::J0 => "j0",
            Self::S1 => "s1",
            Self::S2 => "s2",
            Self::S3 => "s3",
            Self::S4 => "s4",
            Self::Inconsistent => "inconsistent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateJournal {
    pub version: u32,
    pub from: String,
    pub to: String,
    /// `from` was created by adopting the login in `~/.claude`.
    pub adopt: bool,
    pub phase: Phase,
    /// `$HOME` when the swap started. Only ever compared, never a path.
    pub home: String,
    /// Inode of the outgoing login (`~/.claude/.credentials.json`).
    pub live_ino: u64,
    /// Inode of the incoming login (`<root>/<to>/.credentials.json`).
    pub target_ino: u64,
    /// Issue #3808: the device of the incoming file before movement.
    /// Absent in older journals, which cannot establish recovery provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_dev: Option<u64>,
    /// Ownership-authorized dead outgoing file. Never inferred by recovery.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_login: Option<super::super::needs_sign_in::Login>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_lock_ino: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_lock_ino: Option<u64>,
    pub started_at: i64,
    pub pid: u32,
    /// Full identities accepted before exchange; absent in legacy journals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<super::super::login_identity::SwapIdentity>,
    /// Issue #3988: the swap goes by the credit link (`credit_link`), with
    /// the locks it took beyond the refresh locks above. Absent otherwise
    /// and in older journals, which read unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<LinkJournal>,
}

impl RotateJournal {
    /// Whether this is the move into an empty `~/.claude` (issue #4137).
    pub fn is_fill(&self) -> bool {
        self.link.as_ref().is_some_and(|k| k.kind == LinkKind::Fill)
    }
}

/// Issue #3988: which link step a journal records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    /// The fallback's login moves to `~/.claude` and its folder gets a link.
    In,
    /// The linked login goes back to its folder and the host's login to
    /// it. Written by an earlier build of this change; read for recovery.
    Out,
    /// Off a linked login onto another, which then gets the link.
    Through,
    /// A plain file found where the link was goes back to `~/.claude`.
    Back,
    /// Issue #4137: the login moves into a `~/.claude` that never had one,
    /// and its folder gets a link. No login goes out: `from` is `to` and
    /// `live_ino` is 0. A build that does not know it cannot read the
    /// journal, so it stops.
    Fill,
}

/// Where a lock the link steps took lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockAt {
    Home,
    /// The linked profile's folder.
    Profile,
    /// The outgoing profile's folder, for a move through.
    From,
}

/// One lock the link steps took: where, which, and its inode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldLock {
    pub at: LockAt,
    /// The lock's file name, one of `credit_link::LOCKS`.
    pub name: String,
    pub ino: u64,
}

/// Issue #3988: the link step of a journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkJournal {
    pub kind: LinkKind,
    /// The profile that gets the link.
    pub profile: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locks: Vec<HeldLock>,
}
