//! Step 6 of a rotate cycle (issue #1721): under the lock, compare a fresh
//! snapshot with the one the cycle measured from, on only what the decision
//! depends on. Read the state once more when `~/.claude.json` held no
//! account, and reconsider a swap once when its target changed, became
//! live elsewhere or its usage evidence became stale. See
//! "Rotate revalidation" in docs/reference/profile-command.md.
//!
//! The cycle acts on the [`Checked`] result. The shared folder reader
//! reports unreadable records through its usual log.

use super::cycle::Ctx;
use super::decide::{Decision, Reason};
use super::fresh::{self, Reread};
use super::identify::{Account, Skip};
use super::observe::{Measurement, Snap, decide_with, snapshot};
use super::prelude::shared_live;
use super::spend_blocks::credit_entry;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, exists};
use crate::commands::profile::name::ProfileName;
use std::time::Duration;

/// How long step 6 waits, holding the lock, before it reads the state again
/// when `~/.claude.json` held no account. Running sessions rewrite that
/// file, and a read during a rewrite can find no account.
pub const REREAD_PAUSE: Duration = Duration::from_millis(500);

/// Logged when step 6 read the state again after [`REREAD_PAUSE`].
pub const REREAD: &str = "revalidate: ~/.claude.json held no account; read again";

/// What changed during measurement that the decision depends on. Holds no
/// profile name and no account, so its log label cannot leak either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    /// A rotate journal exists.
    Journal,
    /// The live login: `live`, `account`, `proto` or `home_no_oauth`.
    Live,
    Pin,
    /// The overflow entries or the API-key profiles ignored there.
    Overflow,
    /// A swap's target is no longer a candidate: why it is skipped, or
    /// `None` when it is in neither list.
    Target(Option<Skip>),
    /// A swap's target is still a candidate, but its trusted account
    /// is not the one it had when it was measured.
    TargetIdentity,
    Affinity,
}

impl Changed {
    /// Fixed text, or a [`Skip::as_str`] reason; never free text.
    pub fn label(&self) -> String {
        match self {
            Self::Journal => "journal".into(),
            Self::Live => "live".into(),
            Self::Pin => "pin".into(),
            Self::Overflow => "overflow".into(),
            Self::Target(why) => format!("target eligibility: {}", target_reason(*why)),
            Self::TargetIdentity => "target identity".into(),
            Self::Affinity => "organisation affinity".into(),
        }
    }

    /// The reason in the [`reconsidered`] line, for a target change only.
    /// An unchanged snapshot uses the stale reading or shared record line.
    fn retry_reason(&self) -> Option<&'static str> {
        match self {
            Self::Target(why) => Some(target_reason(*why)),
            Self::TargetIdentity => Some("account changed"),
            _ => None,
        }
    }
}

/// A target's reason without the `target eligibility: ` prefix.
fn target_reason(why: Option<Skip>) -> &'static str {
    why.map_or("gone", Skip::as_str)
}

#[path = "candidate_identity.rs"]
mod candidate_identity;
pub use candidate_identity::accounts_with;

/// Whether `name` is a candidate in `fresh` and holds the account it held
/// in `first`, by [`Account::same`]. A profile with no account in both
/// counts as unchanged, as an API-key profile may have none.
fn still_eligible(first: &Snap, fresh: &Snap, name: &ProfileName) -> bool {
    let of = |s: &Snap| {
        let found = s.candidate_accounts.iter().find(|(n, _)| n == name);
        found.and_then(|(_, a)| a.clone())
    };
    let same = match (of(first), of(fresh)) {
        (Some(a), Some(b)) => a.same(&b) && a.org() == b.org(),
        (None, None) => true,
        _ => false,
    };
    fresh.candidates.contains(name) && same
}

fn same_account(a: Option<&Account>, b: Option<&Account>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.same(b) && a.org() == b.org(),
        (None, None) => true,
        _ => false,
    }
}

/// What changed between `first` and `fresh` that `decision` depends on.
/// Other profiles joining or leaving the candidates, their accounts, and
/// whether sessions can be seen, are not compared: losing sight of sessions
/// makes every profile `link not possible` where no link can be made, which a swap's target rule
/// already catches.
pub fn changed(first: &Snap, fresh: &Snap, decision: &Decision, journal: bool) -> Vec<Changed> {
    // Every field is named, so a field added to `Snap` does not compile
    // until it is classified here.
    let Snap {
        live,
        proto,
        account,
        trusted_live,
        ended_owner,
        identity_refusal,
        // Only say why a reading above is missing, and only log.
        identity_cause: _,
        candidate_refusals: _,
        candidates: _,
        skips: _,
        sees_sessions: _,
        // Issue #2820: only logs, and only from the cycle's first snapshot.
        unreadable: _,
        // Issue #3495: only logs, and only from the cycle's first snapshot.
        counted: _,
        overflow,
        pin,
        ignored,
        unmarked,
        // Only says how a mark in `overflow` was made, and only logs.
        detected_mark: _,
        home_no_oauth,
        // A swap's target only, through `still_eligible` below.
        candidate_accounts: _,
        // Issue #3750: read again by each snapshot; a target within the
        // margin is left out of `candidates`, which `still_eligible` checks.
        sign_in_ends: _,
        // The logins those are read for; follows from the fields above.
        sign_in_logins: _,
        // Read from config; not compared (#2218 decision 11).
        live_excluded: _,
        // Issue #3988: a property of the host; a target a running session
        // then skips is caught by `candidates`.
        link_unavailable: _,
    } = first;
    let mut why = Vec::new();
    if journal {
        why.push(Changed::Journal);
    }
    if *live != fresh.live
        || *proto != fresh.proto
        || *account != fresh.account
        || *identity_refusal != fresh.identity_refusal
        || !same_account(trusted_live.as_ref(), fresh.trusted_live.as_ref())
        || !same_account(ended_owner.as_ref(), fresh.ended_owner.as_ref())
        || *home_no_oauth != fresh.home_no_oauth
    {
        why.push(Changed::Live);
    }
    if *pin != fresh.pin {
        why.push(Changed::Pin);
    }
    if *overflow != fresh.overflow || *ignored != fresh.ignored || *unmarked != fresh.unmarked {
        why.push(Changed::Overflow);
    }
    if let Decision::Swap { to, .. } = decision {
        if !fresh.candidates.contains(to) {
            let skip = fresh.skips.iter().find(|(n, _)| n == to).map(|(_, s)| *s);
            why.push(Changed::Target(skip));
        } else if !still_eligible(first, fresh, to) {
            why.push(Changed::TargetIdentity);
        }
    }
    why
}

/// What step 6 does with the measurement.
pub enum Verdict {
    /// Nothing the decision depends on changed.
    Proceed,
    /// Reusing the probes selected another target or led to a stay.
    /// Use `m` and `fresh` for the rest of the cycle and log `line`.
    Reconsidered {
        m: Box<Measurement>,
        fresh: Box<Snap>,
        line: String,
    },
    /// Skip the cycle; the log line names what changed.
    Skip(Vec<Changed>),
}

/// Step 6's result: whether the state was read twice, and the verdict on
/// the last read.
pub struct Checked {
    /// The cycle logs [`REREAD`] before acting on `verdict`.
    pub reread: bool,
    pub verdict: Verdict,
}

/// A fresh snapshot and what changed since `first`.
fn compare(
    ctx: &Ctx,
    state: &State,
    first: &Snap,
    decision: &Decision,
) -> Result<(Snap, Vec<Changed>), ProfileError> {
    let journal = exists(&ctx.rs.journal);
    let mut fresh = snapshot(ctx, state)?;
    let groups = super::cycle::claimed::current(&ctx.store, &ctx.rs);
    super::cycle::claimed::omit(&mut fresh, &groups);
    let why = changed(first, &fresh, decision, journal);
    Ok((fresh, why))
}

/// `~/.claude.json` held an account in step 3 and none now, and nothing
/// else changed that a second read could not clear. A different account,
/// a journal, a pin or an overflow change is never read again.
fn home_blinked(first: &Snap, fresh: &Snap, why: &[Changed]) -> bool {
    first.account.is_some()
        && (fresh.account.is_none()
            || matches!(fresh.live, super::identify::LiveId::HomeUnreadable(_)))
        && why
            .iter()
            .all(|c| *c == Changed::Live || c.retry_reason().is_some())
}

/// Revalidates `m`, decided on `first`, under the lock the caller holds.
/// `failed_before` is the count of failed live probes before this cycle's,
/// so a re-decision does not count the live probe twice. Probes nothing.
/// Each retry is made at most once, in line, with no loop: the state is
/// read again after [`REREAD_PAUSE`] when `~/.claude.json` held no account,
/// and usage-based swaps pass the freshness gate on the probes already
/// taken, limited to fresh candidates with unchanged accounts. A target-only
/// change also permits reconsideration on those probes. Issue #3750: gives
/// `first` the end times read under the lock, which its ALERTs then use.
pub fn check(
    ctx: &mut Ctx,
    state: &State,
    first: &mut Snap,
    m: &Measurement,
    failed_before: u32,
) -> Result<Checked, ProfileError> {
    let (mut fresh, mut why) = compare(ctx, state, first, &m.decision)?;
    let reread = home_blinked(first, &fresh, &why);
    if reread {
        (ctx.pause)(ctx);
        (fresh, why) = compare(ctx, state, first, &m.decision)?;
    }
    // Re-evaluate the permitted pool under the execution lock. A newly
    // available same-organisation alternative can invalidate a crossing;
    // existing measurements are reused, without probing under the lock.
    if why.is_empty()
        && matches!(m.decision, Decision::Swap { .. })
        && let Some((probe, probes)) = &m.probed
    {
        let probes = probes
            .iter()
            .filter(|(n, _)| fresh.candidates.contains(n))
            .cloned()
            .collect();
        let counted = std::mem::replace(&mut ctx.failed_live, failed_before);
        let refreshed = decide_with(
            ctx,
            &fresh,
            probe.clone(),
            probes,
            m.measured_at,
            &m.seen.extra,
        );
        ctx.failed_live = counted;
        if refreshed?.decision != m.decision {
            why.push(Changed::Affinity);
        }
    }
    let ends = fresh.sign_in_ends.clone();
    let verdict = reconsider(ctx, first, fresh, why, m, failed_before)?;
    first.sign_in_ends = ends;
    Ok(Checked { reread, verdict })
}

/// The verdict on `fresh`: proceed, skip, or one re-decision of a swap
/// with an unchanged snapshot or a target-only change.
fn reconsider(
    ctx: &mut Ctx,
    first: &Snap,
    fresh: Snap,
    why: Vec<Changed>,
    m: &Measurement,
    failed_before: u32,
) -> Result<Verdict, ProfileError> {
    let unchanged = why.is_empty();
    let gated = fresh::gated(m, &fresh::credit_logins(first)).is_some(); // #3778
    let (old, kind, reason) = match (&m.decision, why.as_slice()) {
        (Decision::Swap { to, reason }, []) => (to, *reason, "stale reading"),
        (_, []) => return Ok(Verdict::Proceed),
        (Decision::Swap { to, reason: kind }, [only]) => match only.retry_reason() {
            Some(reason) => (to, *kind, reason),
            None => return Ok(Verdict::Skip(why)),
        },
        _ => return Ok(Verdict::Skip(why)),
    };
    let updated = shared_live::before_swap(ctx, m);
    if unchanged && !gated {
        return Ok(Verdict::Proceed);
    }
    // A stub that built the measurement by hand kept no probes: no retry.
    let Some((probe, probes)) = &m.probed else {
        return Ok(if unchanged {
            Verdict::Proceed
        } else {
            Verdict::Skip(why)
        });
    };
    let probes = probes
        .iter()
        .filter(|(n, _)| still_eligible(first, &fresh, n))
        .cloned()
        .collect();
    // Reusing the live probe must leave the failure count unchanged.
    let counted = std::mem::replace(&mut ctx.failed_live, failed_before);
    // Keep the cycle's evidence, including the identities of the logins
    // it confirmed before the lock.
    let retry = decide_with(
        ctx,
        &fresh,
        probe.clone(),
        probes,
        m.measured_at,
        updated.as_ref().unwrap_or(&m.seen.extra),
    );
    // Issue #1870: no read under the lock; a stale retry target is unknown.
    let retry = retry.and_then(|r| fresh::gate(ctx, &fresh, r, Reread::Never));
    ctx.failed_live = counted;
    let retry = retry?;
    debug_assert_eq!(
        retry.failed, m.failed,
        "a revalidation retry must count failed live probes as the first decision did"
    );
    if unchanged && retry.decision == m.decision {
        return Ok(Verdict::Proceed);
    }
    let shared = unchanged && updated.is_some();
    let eligible = matches!(&retry.decision, Decision::Swap { to, .. }
        if still_eligible(first, &fresh, to));
    let retry = credit_entry::hold(ctx, &fresh, Box::new(retry));
    // A usage reading can confirm room without settling entry. Sharing
    // alone must not cost a move to a still eligible, fresh target.
    let extra = &retry.seen.extra;
    let replacement = matches!(&retry.decision, Decision::Swap { to, .. }
        if eligible && extra.confirmed.contains(to) && !extra.live_elsewhere.contains(to));
    let line = match shared {
        true if kind != Reason::Upgrade && !replacement => {
            let original = fresh::gate(ctx, &fresh, m.clone(), Reread::Never)?;
            return Ok(if original.decision == m.decision {
                Verdict::Proceed
            } else {
                Verdict::Skip(why)
            });
        }
        true if eligible => format!("revalidate: target {old} now live elsewhere; reconsidered"),
        true if kind == Reason::Upgrade && retry.decision == Decision::Stay => {
            format!("revalidate: upgrade target {old} now live elsewhere; staying")
        }
        false if eligible => reconsidered(old, reason),
        _ => return Ok(Verdict::Skip(why)),
    };
    Ok(Verdict::Reconsidered {
        m: retry,
        fresh: Box::new(fresh),
        line,
    })
}

/// `skip: state changed during measurement (<labels>)`; the bare
/// [`super::log::msg::CHANGED`] for no labels, which older readers match.
pub fn changed_line(why: &[Changed]) -> String {
    let text = super::log::msg::CHANGED;
    if why.is_empty() {
        return text.to_string();
    }
    let labels: Vec<String> = why.iter().map(Changed::label).collect();
    format!("{text} ({})", labels.join(", "))
}

/// A swap's target changed, or went stale under the lock, and the
/// re-decision chose another. `reason` is a bare [`Skip::as_str`], `gone`,
/// or `account changed`; or `stale reading` when the snapshot is unchanged
/// and the target's reading went stale under the lock.
pub fn reconsidered(old: &ProfileName, reason: &str) -> String {
    format!("revalidate: target {old} no longer eligible ({reason}); reconsidered")
}
