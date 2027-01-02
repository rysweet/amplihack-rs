//! Short-lived credential identity bound to non-secret file metadata.
//! A refresh invalidates the binding; only a fresh reading can authorize it.

use super::cred_identity::{ReadFn, identity_budget, identity_read_timeout};
use super::identify::{Account, LoginKind, login_kind};
use crate::commands::profile::auto_switch::kit::{CREDS, dir_writable_by_others, euid};
use crate::commands::profile::usage_direct::{Refused, reason};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Sanitized full account provenance, stored only in the existing state files.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Identity(serde_json::Value);
impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Identity(<redacted>)")
    }
}
impl Identity {
    /// Recover only the identity already retained in trusted state.
    pub(super) fn account(&self) -> Option<Account> {
        Account::from_block(&self.0)
    }

    /// Capture an account returned by the trusted reader.
    pub fn new(account: &Account) -> Self {
        Self(account.block())
    }
    /// Compare all available account and organization fields; invalid state refuses.
    pub fn names(&self, account: &Account) -> bool {
        Account::from_block(&self.0).is_some_and(|prior| prior.same(account))
    }
    /// Issue #1947: the load-time rule for a stored block, kept with the other
    /// readers of these keys in [`Account::block_is_valid`].
    pub fn valid(&self) -> bool {
        Account::block_is_valid(&self.0)
    }
}

/// The full identities authorized before an exchange; no token is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwapIdentity {
    /// The authorized outgoing OAuth account, or an explicit platform login.
    pub outgoing: Option<Identity>,
    /// The authorized incoming OAuth account, or an explicit platform login.
    pub incoming: Option<Identity>,
}
impl SwapIdentity {
    /// Retain validated evidence for interrupted recovery.
    pub fn new(outgoing: Option<&Account>, incoming: Option<&Account>) -> Self {
        Self {
            outgoing: outgoing.map(Identity::new),
            incoming: incoming.map(Identity::new),
        }
    }
    /// Fresh evidence must identify exactly the accounts authorized before movement.
    pub fn names(&self, outgoing: Option<&Account>, incoming: Option<&Account>) -> bool {
        let same = |prior: Option<&Identity>, now: Option<&Account>| match (prior, now) {
            (Some(prior), Some(now)) => prior.names(now),
            (None, None) => true,
            _ => false,
        };
        same(self.outgoing.as_ref(), outgoing) && same(self.incoming.as_ref(), incoming)
    }
}

/// Fixed, redacted refusal; no file content or server response is included.
pub const UNAVAILABLE: &str =
    "trusted login identity unavailable or changed; retry after checking profile verify";

/// Issue #1962: why a login's identity was not read, besides the
/// `usage_direct::reason` of a request that was made. Fixed text, so no server
/// answer can reach a log. See "Identity read causes" in
/// docs/reference/profile-command.md.
pub const DIR_NOT_PRIVATE: &str = "directory not private";
pub const LOGIN_UNTRUSTED: &str = "login file not trusted";
pub const LOGIN_CHANGED: &str = "login changed during read";
pub const BUDGET_SPENT: &str = "identity read budget used up";

/// The refusal for a failed read: a cause gets the fixed start, and a fixed
/// refusal that already says what failed stays as it is.
pub fn unavailable_line(cause: &str) -> String {
    if cause.starts_with("trusted login identity") {
        cause.to_string()
    } else {
        format!("trusted login identity unavailable: {cause}")
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    /// Device, inode, owner, group and mode: group write is accepted only
    /// for the directory's group, so a new group is a new set of writers.
    directory: (u64, u64, u32, u32, u32),
    file: FileStamp,
}
#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
    uid: u32,
    mode: u32,
    links: u64,
}

fn stamp(dir: &Path) -> Result<Stamp, &'static str> {
    let d = fs::symlink_metadata(dir).map_err(|_| LOGIN_UNTRUSTED)?;
    if !d.is_dir() || d.uid() != euid() || dir_writable_by_others(dir, &d) {
        return Err(DIR_NOT_PRIVATE);
    }
    let f = fs::symlink_metadata(dir.join(CREDS)).map_err(|_| LOGIN_UNTRUSTED)?;
    if !f.is_file()
        || f.uid() != euid()
        || f.mode() & 0o022 != 0
        || f.nlink() != 1
        || d.dev() != f.dev()
    {
        return Err(LOGIN_UNTRUSTED);
    }
    Ok(Stamp {
        directory: (d.dev(), d.ino(), d.uid(), d.gid(), d.mode()),
        file: FileStamp {
            dev: f.dev(),
            ino: f.ino(),
            len: f.len(),
            modified: (f.mtime(), f.mtime_nsec()),
            changed: (f.ctime(), f.ctime_nsec()),
            uid: f.uid(),
            mode: f.mode(),
            links: f.nlink(),
        },
    })
}

/// Whether a private live file is still the inode installed by the swap.
/// This classifies the snapshot only; ended-login movement repeats ownership checks.
pub(super) fn retained_file(dir: &Path, proof: &super::swap_provenance::LiveCredentials) -> bool {
    stamp(dir).is_ok_and(|s| (s.file.dev, s.file.ino) == (proof.dev, proof.ino))
}

/// Local token presence from an unchanged trusted file, without a request.
pub(super) fn trusted_token_present(dir: &Path) -> Result<(), &'static str> {
    let before = stamp(dir)?;
    crate::commands::profile::usage_direct::token_present(dir)?;
    if stamp(dir)? != before {
        return Err(LOGIN_CHANGED);
    }
    Ok(())
}

/// Shared identity-work budget; unrelated usage measurement is excluded.
/// Holds this cycle's local-only folders: [`Reader::bound`] reads their local identity.
pub struct Budget {
    /// The incoming refusal from this swap's own scan, for the cycle alone.
    pub(super) claimed: RefCell<Option<Box<(Bound, super::identity_claims::Claims)>>>,
    started: Cell<Instant>,
    now: fn() -> Instant,
    /// Issue #3181: set for the rest of a cycle that has decided on a swap
    /// the live login needs, so that swap is never refused for the budget.
    /// Also set for all of `profile switch` (#4149).
    waived: Cell<bool>,
    local_only: RefCell<Vec<PathBuf>>,
    home: RefCell<Option<PathBuf>>,
    /// Issue #2378: each folder this cycle tried to renew, with the reason
    /// the renewal failed (`None` when it did not), so a second snapshot of
    /// the same cycle sends no second refresh. Issue #3748: with the server's refusal.
    renewed: RefCell<Vec<(PathBuf, Option<Refused>)>>,
    /// Issue #3945: the profile root and the refresh a swap's own reads may
    /// use, set once by a cycle that may write logins. `None` refreshes
    /// nothing, as in a read-only run.
    refresh: RefCell<Option<(PathBuf, super::prelude::live_refresh::RefreshFn)>>,
}
impl Budget {
    /// Start a new identity-work budget, with no local-only folder.
    pub fn new() -> Self {
        Self {
            claimed: RefCell::new(None),
            started: Cell::new(Instant::now()),
            now: Instant::now,
            waived: Cell::new(false),
            local_only: RefCell::new(Vec::new()),
            home: RefCell::new(None),
            renewed: RefCell::new(Vec::new()),
            refresh: RefCell::new(None),
        }
    }
    /// Test only: a budget whose clock is `now`, so a test can let time
    /// pass during a refresh without waiting for it.
    #[cfg(test)]
    pub fn with_clock(now: fn() -> Instant) -> Self {
        let budget = Self::new();
        Self {
            started: Cell::new(now()),
            now,
            ..budget
        }
    }
    /// [`Budget::reset`], then the waiver unless a cycle asked. Issue #4149:
    /// without hand-change recovery the prelude is that of `profile switch`,
    /// where a person named the login, so no read of it, snapshot or swap,
    /// is refused for the allowance.
    pub(super) fn begin(&self, hand_change: bool) {
        self.reset();
        if !hand_change {
            self.waive();
        }
    }
    /// Begin the next cycle's identity work: a full allowance, no waiver,
    /// and no renewal tried yet.
    pub fn reset(&self) {
        self.started.set((self.now)());
        self.waived.set(false);
        self.renewed.borrow_mut().clear();
        self.claimed.take();
    }
    /// Issue #3181: the rest of this cycle's identity reads are not bound
    /// by the allowance. Each read stays bound by its own timeout, and every
    /// other identity check still runs. Cleared by [`Budget::reset`].
    pub fn waive(&self) {
        self.waived.set(true);
    }
    /// Whether another bounded identity read may start.
    pub fn available(&self) -> bool {
        self.waived.get() || self.elapsed() < identity_budget()
    }
    /// Charged identity work, excluding usage measurement and excess transport time.
    pub(super) fn elapsed(&self) -> Duration {
        (self.now)().saturating_duration_since(self.started.get())
    }
    /// Test only: leave the allowance used up without waiting for it.
    #[cfg(test)]
    pub fn spend(&self) {
        let back = identity_budget() * 2;
        let origin = (self.now)()
            .checked_sub(back)
            .expect("the monotonic clock is far enough from its origin");
        self.started.set(origin);
    }
    /// Exclude time spent measuring usage from the identity-work deadline.
    pub fn exclude_measurement(&self, elapsed: Duration) {
        self.exclude(elapsed);
    }
    /// A transport failure costs at most this read's existing time bound.
    /// Only its excess time is excluded; earlier work stays charged.
    pub(super) fn read(
        &self,
        read: &dyn Fn(&Path) -> Result<Account, &'static str>,
        dir: &Path,
    ) -> Result<Account, &'static str> {
        let started = (self.now)();
        let result = read(dir);
        if matches!(result, Err(reason::TRANSPORT)) {
            let elapsed = (self.now)().saturating_duration_since(started);
            self.exclude(elapsed.saturating_sub(identity_read_timeout()));
        }
        result
    }
    fn exclude(&self, elapsed: Duration) {
        // The measured interval starts after this budget, so shifting its
        // origin cannot exceed the current monotonic time. On an impossible
        // overflow retain the expired budget rather than grant more time.
        if let Some(origin) = self.started.get().checked_add(elapsed) {
            self.started.set(origin);
        }
    }
    /// Replace local-only folders. `home` is `$HOME`: `~/.claude` uses `~/.claude.json`.
    /// Keep raw and canonical paths so symlinked ancestors still match.
    pub fn set_local_only(&self, home: &Path, dirs: Vec<PathBuf>) {
        *self.home.borrow_mut() = Some(home.to_path_buf());
        *self.local_only.borrow_mut() = dirs.iter().flat_map(|d| both_forms(d)).collect();
    }
    /// Issue #2218: adds `dir` to the local-only folders.
    pub fn add_local_only(&self, dir: &Path) {
        self.local_only.borrow_mut().extend(both_forms(dir));
    }
    fn is_local_only(&self, dir: &Path) -> bool {
        let forms = both_forms(dir);
        self.local_only.borrow().iter().any(|d| forms.contains(d))
    }
    /// The account of a local-only folder, from its `.claude.json`, or
    /// `~/.claude.json` for `~/.claude`. No request is made.
    fn local_account(&self, dir: &Path) -> Result<Account, &'static str> {
        let home = self.home.borrow();
        let source = match home.as_deref() {
            Some(h) if same_dir(dir, &h.join(".claude")) => h,
            _ => dir,
        };
        super::identify::excluded_offline::local_account(source).ok_or(UNAVAILABLE)
    }
}

/// `dir` as given and, when it resolves, canonicalised. A path that does
/// not resolve names no folder holding a login, so its raw form is enough.
fn both_forms(dir: &Path) -> Vec<PathBuf> {
    let mut forms = vec![dir.to_path_buf()];
    if let Ok(c) = fs::canonicalize(dir)
        && c != dir
    {
        forms.push(c);
    }
    forms
}

/// Whether `a` and `b` name the same folder, by raw or canonical path.
fn same_dir(a: &Path, b: &Path) -> bool {
    let b = both_forms(b);
    both_forms(a).iter().any(|x| b.contains(x))
}

/// The bounded reader and the budget shared by all of its callers.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    /// Credential-bound account reader, or an explicit synthetic test reader.
    pub read: &'a dyn Fn(&Path) -> Result<Account, &'static str>,
    /// Identity-work deadline shared by this cycle's readers.
    pub budget: &'a Budget,
}

/// Evidence kept only in memory. Debug never exposes account or metadata.
#[derive(Clone)]
pub struct Bound {
    dir: PathBuf,
    stamp: Stamp,
    account: Option<Account>,
}
impl std::fmt::Debug for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bound(..)")
    }
}
impl Bound {
    /// The account returned for this login; absent for platform logins and,
    /// in a claim scan, for a login with no oauth token or an ended sign-in.
    pub fn account(&self) -> Option<&Account> {
        self.account.as_ref()
    }
    /// Whether the observed private directory and login are unchanged.
    pub fn current(&self) -> bool {
        stamp(&self.dir).is_ok_and(|now| now == self.stamp)
    }
    /// Non-secret file identity captured by this accepted reading.
    pub(super) fn device_inode(&self) -> (u64, u64) {
        (self.stamp.file.dev, self.stamp.file.ino)
    }
    /// Rebinds the exact login after our journalled rename while its
    /// refresh lock is held. Rename changes ctime, never file contents,
    /// inode, size, mtime, owner, mode or link count.
    pub fn moved_to(&self, dir: &Path) -> Result<Self, &'static str> {
        let after = stamp(dir)?;
        let mut expected = self.stamp.file.clone();
        expected.changed = after.file.changed;
        if expected != after.file {
            return Err(LOGIN_CHANGED);
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            stamp: after,
            account: self.account.clone(),
        })
    }
    /// Full account continuity, allowing a same-account credential refresh.
    pub fn same(&self, other: &Self) -> bool {
        match (&self.account, &other.account) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        }
    }
}
#[path = "login_bound.rs"]
mod bound;

#[path = "login_ended.rs"]
mod ended;
pub(super) use ended::Ended;

/// Default bounded reader for standalone rotation entry points.
pub fn default_read() -> ReadFn {
    super::cred_identity::DEFAULT_READ
}

#[cfg(test)]
#[path = "tests_bound_identity.rs"]
mod tests;

#[cfg(test)]
#[path = "tests_identity_budget.rs"]
mod budget_tests;

#[path = "login_renew.rs"]
mod renew;
