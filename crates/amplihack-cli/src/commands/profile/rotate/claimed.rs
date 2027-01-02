//! A refused incoming account cannot supply room. Keep only file versions
//! and profile names. This evidence can exclude a target, never authorize one.
use super::super::identity_claims::{self, Claims};
use super::super::ledger::RotateState;
use super::super::log::Sink;
use super::super::login_identity::Bound;
use super::super::observe::{Measurement, Snap, decide_with};
use super::{Ctx, event_read};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, State};
use crate::commands::profile::expected;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

const FILE: &str = "claimed-targets.json";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Version {
    dev: u64,
    ino: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

fn version(path: &Path) -> std::io::Result<Option<Version>> {
    let m = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(Version {
        dev: m.dev(),
        ino: m.ino(),
        size: m.len(),
        modified: (m.mtime(), m.mtime_nsec()),
        changed: (m.ctime(), m.ctime_nsec()),
    }))
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Files {
    login: Option<Version>,
    record: Option<Version>,
}

impl Files {
    fn at(store: &ProfileStore, state: &State, name: &str) -> Option<Self> {
        let name = ProfileName::parse(name).ok()?;
        let dir = store.verify_profile_dir(&name).ok()?;
        Some(Self {
            login: version(&dir.join(CREDS)).ok()?,
            record: version(&expected::path(state, name.as_str())).ok()?,
        })
    }
}

// One scan covers all the unrecorded copies. A recorded claimer may
// still be moved under its own authorization, even in this same cycle.
#[derive(Serialize, Deserialize)]
pub(in crate::commands::profile::rotate) struct Group {
    target: String,
    profiles: BTreeMap<String, Files>,
}

impl Group {
    fn current(&self, store: &ProfileStore, state: &State) -> bool {
        self.profiles.len() > 1
            && self
                .profiles
                .get(&self.target)
                .is_some_and(|f| f.login.is_some() && f.record.is_none())
            && self
                .profiles
                .iter()
                .all(|(name, f)| Files::at(store, state, name).as_ref() == Some(f))
    }

    fn applies(&self, name: &ProfileName) -> bool {
        self.profiles
            .get(name.as_str())
            .is_some_and(|f| f.record.is_none())
    }

    /// The profiles without a record, the target first, then by name.
    fn left_out(&self) -> Vec<&str> {
        let others = self
            .profiles
            .iter()
            .filter(|(n, f)| **n != self.target && f.record.is_none());
        std::iter::once(self.target.as_str())
            .chain(others.map(|(n, _)| n.as_str()))
            .collect()
    }

    /// One description for each profile left out.
    pub(in crate::commands::profile::rotate) fn lines(&self) -> Vec<String> {
        let all: Vec<_> = self.profiles.keys().map(String::as_str).collect();
        self.left_out()
            .into_iter()
            .map(|name| description(name, &all))
            .collect()
    }

    /// What to do when every profile of the account is left out.
    pub(in crate::commands::profile::rotate) fn unused(&self) -> Option<String> {
        let names = self.left_out();
        (names.len() == self.profiles.len()).then(|| unused_line(&names))
    }
}

/// `all` may include `name` itself.
fn description(name: &str, all: &[&str]) -> String {
    let others: Vec<_> = all.iter().copied().filter(|n| *n != name).collect();
    format!("{name} (account claimed by {})", others.join(", "))
}

/// Without a record nothing says which profile is meant to hold the account,
/// so this names no profile to keep.
fn unused_line(names: &[&str]) -> String {
    format!(
        "{} hold one account and none has an account record, so the account's room is not \
         used on this host; amplihack cannot tell which of them should keep it; fix: run \
         'amplihack profile login <name>' for each one that should hold a different account, \
         with the browser signed out of claude.ai or in a private window.",
        names.join(", ")
    )
}

pub(in crate::commands::profile::rotate) fn current(
    store: &ProfileStore,
    rs: &RotateState,
) -> Vec<Group> {
    let Ok(Some(raw)) = rs.read(&rs.dir.join(FILE), "claimed targets") else {
        return Vec::new();
    };
    let Ok(state) = State::new(store.root()) else {
        return Vec::new();
    };
    let mut groups = serde_json::from_slice::<Vec<Group>>(&raw).unwrap_or_default();
    groups.retain(|g| g.current(store, &state));
    groups
}

pub(in crate::commands::profile::rotate) fn omit(snap: &mut Snap, groups: &[Group]) {
    let available = |name: &ProfileName| !groups.iter().any(|g| g.applies(name));
    snap.candidates.retain(available);
    // A temporary read failure must not promote a known duplicate back
    // to unknown plan room or let a running copy become a credit pointer.
    snap.skips.retain(|(name, _)| available(name));
}

pub(in crate::commands::profile::rotate) fn entries(groups: &[Group]) -> String {
    groups
        .iter()
        .flat_map(Group::lines)
        .map(|line| skipped(&line))
        .collect()
}

fn skipped(line: &str) -> String {
    format!("; skipped {line}")
}

/// The scan belongs to the refused swap. Capture the file versions before
/// checking its bindings again, so a replacement cannot inherit a refusal.
pub(super) fn remember(
    ctx: &Ctx,
    state: &State,
    snap: &mut Snap,
    to: &ProfileName,
    (incoming, scan): (Bound, Claims),
    out: &mut Sink,
    t: i64,
) {
    let mut groups = current(&ctx.store, &ctx.rs);
    let group = std::iter::once(to)
        .chain(&scan.claimers)
        .map(|n| Some((n.to_string(), Files::at(&ctx.store, state, n.as_str())?)))
        .collect::<Option<BTreeMap<_, _>>>()
        .map(|profiles| Group {
            target: to.to_string(),
            profiles,
        });
    if !groups.iter().any(|g| g.applies(to)) {
        let others: Vec<_> = scan.claimers.iter().map(ProfileName::as_str).collect();
        let advice = group.as_ref().and_then(Group::unused).unwrap_or_else(|| {
            "Keep the account in one profile and sign in to a different account in the others."
                .to_string()
        });
        out.emit(
            t,
            &format!(
                "ALERT: trusted login identity: incoming login is claimed by another profile. \
                 Target {to}, claimed by {}. {advice}",
                others.join(", ")
            ),
        );
    }
    // Always make progress this cycle, even if a file changed during the scan.
    snap.candidates.retain(|n| n != to);
    let Some(group) = group else { return };
    if !incoming.current()
        || !scan.current_ignoring(&ctx.store, state, None)
        || !group.current(&ctx.store, state)
    {
        return;
    }
    // A newly discovered copy can join a group we already knew.
    groups.retain(|g| {
        !g.profiles
            .keys()
            .any(|n| group.profiles.get(n).is_some_and(|f| f.record.is_none()))
    });
    groups.push(group);
    omit(snap, &groups);
    if let Ok(raw) = serde_json::to_vec(&groups)
        && ctx.rs.write(FILE, &raw).is_err()
    {
        out.emit(t, "warning: could not save claimed targets");
    }
}

/// Reuse the live probe and any measurements already taken. A watch may
/// still have unread targets, on the original walk's deadline.
pub(super) fn again(
    ctx: &Ctx,
    snap: &Snap,
    mut m: Measurement,
) -> Result<Measurement, ProfileError> {
    m.fresh_lines.clear();
    if m.seen.extra.pending_walk.is_some() {
        return event_read::walk::resume_walk(m, ctx, snap);
    }
    let Some((live, mut probes)) = m.probed.take() else {
        m.decision = super::Decision::Alert;
        return Ok(m);
    };
    probes.retain(|(n, _)| snap.candidates.contains(n));
    m.seen.extra.model_avoided.clear();
    decide_with(ctx, snap, live, probes, m.measured_at, &m.seen.extra)
}

/// A first preview has no swap scan. Use only the trusted accounts its
/// snapshot already read and the same expected-record comparisons. Returns
/// the cycle line's entries and a sentence for each account left unused.
pub(in crate::commands::profile::rotate) fn preview(
    ctx: &Ctx,
    state: &State,
    snap: &mut Snap,
) -> (String, Vec<String>) {
    let groups = current(&ctx.store, &ctx.rs);
    omit(snap, &groups);
    let mut lines = entries(&groups);
    let mut unused: Vec<_> = groups.iter().filter_map(Group::unused).collect();
    let records: BTreeMap<_, _> = ctx
        .store
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|raw| ProfileName::parse(&raw).ok())
        .map(|name| {
            let record = identity_claims::record(state, &name);
            (name, record)
        })
        .collect();
    let accounts: BTreeMap<_, _> = snap
        .candidate_accounts
        .iter()
        .filter_map(|(n, a)| a.as_ref().map(|a| (n, a)))
        .collect();
    let mut omitted = std::collections::BTreeSet::new();
    snap.candidates.retain(|to| {
        if omitted.contains(to) {
            return false;
        }
        let Some(&a) = accounts.get(to) else {
            return true;
        };
        if !matches!(records.get(to), Some(Ok(None))) {
            return true;
        }
        let mut left_out = vec![to];
        let others: Vec<_> = records
            .iter()
            .filter_map(|(n, rec)| {
                let claims = rec
                    .as_ref()
                    .is_ok_and(|r| r.as_ref().is_some_and(|r| r.names(a)))
                    || accounts.get(n).is_some_and(|other| a.same(other));
                if n == to || !claims {
                    return None;
                }
                if matches!(rec, Ok(None)) {
                    omitted.insert(n.clone());
                    left_out.push(n);
                }
                Some(n.as_str())
            })
            .collect();
        if others.is_empty() {
            return true;
        }
        let all: Vec<_> = std::iter::once(to.as_str()).chain(others).collect();
        // A saved group has already given its profiles an entry.
        for n in left_out
            .iter()
            .filter(|n| !groups.iter().any(|g| g.applies(n)))
        {
            lines.push_str(&skipped(&description(n.as_str(), &all)));
        }
        if left_out.len() == all.len() {
            unused.push(unused_line(&all));
        }
        false
    });
    (lines, unused)
}
