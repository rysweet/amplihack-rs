//! Durable ownership of refresh locks before bounded final identity requests.
use super::super::ledger::{LinkJournal, LinkKind};
use super::*;

/// The outgoing login's inode for the journal: 0 when none goes out.
pub(super) fn live_ino(from: &Source, live: &Path) -> Option<u64> {
    match from {
        Source::Empty => Some(0),
        _ => ino_at(live),
    }
}

/// Journal preflight before acquiring locks; no display/profile/login moves occur.
#[allow(clippy::too_many_arguments)]
pub(super) fn begin(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    from: &Source,
    to: &ProfileName,
    now: i64,
    live: &Path,
    target: &Path,
) -> Result<RotateJournal, ProfileError> {
    let name = match from {
        Source::Profile(name) => name.clone(),
        Source::Adopt => adoption_name(store)?,
        Source::Empty => to.clone(),
    };
    let mut j = RotateJournal {
        version: 1,
        from: name.to_string(),
        to: to.to_string(),
        // No adoption directory has been created. Cleanup must not delete one
        // another writer might create while identity reads are in progress.
        adopt: false,
        phase: Phase::Checking,
        home: home
            .to_str()
            .ok_or_else(|| refused("HOME is not UTF-8"))?
            .into(),
        live_ino: live_ino(from, live).ok_or_else(|| refused(LOGIN_NOT_MOVABLE))?,
        target_ino: ino_at(target).ok_or_else(|| refused(LOGIN_NOT_MOVABLE))?,
        target_dev: Some(fs::symlink_metadata(target)?.dev()),
        ended_login: None,
        home_lock_ino: None,
        to_lock_ino: None,
        started_at: now,
        pid: std::process::id(),
        identity: None,
        // Issue #4137: from the first write, so an older build stops at it.
        link: (*from == Source::Empty).then(|| LinkJournal {
            kind: LinkKind::Fill,
            profile: to.to_string(),
            locks: Vec::new(),
        }),
    };
    let held = (|| {
        rs.save_journal(&j)?;
        j.home_lock_ino = Some(take_lock(&home.join(".claude"))?);
        rs.save_journal(&j)?;
        j.to_lock_ino = Some(take_lock(&store.root().join(to.as_str()))?);
        step(rs, &mut j, Phase::Checking)
    })();
    if let Err(error) = held {
        release_locks(store, home, &j);
        if let Err(cleanup) = rs.delete_journal() {
            eprintln!("warning: preflight lock journal retained: {cleanup}");
        }
        return Err(error);
    }
    Ok(j)
}
