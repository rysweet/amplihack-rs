//! Try one revalidated decision under the state lock. Only a positive
//! incoming claim can return to target selection.
use super::super::alert::{alert_key, alert_once};
use super::super::identify::{LiveId, excluded_offline::unproven_live};
use super::super::ledger::RotateLedger;
use super::super::log::{Sink, msg};
use super::super::observe::{Measurement, Snap};
use super::super::overflow_msg::CheckNote;
use super::super::overflow_record::{note_live, refuse_key, target_check};
use super::super::swap::{self, Source};
use super::super::swap_check::credit_link_words as words;
use super::{Ctx, Decision, claimed};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, exists};
use crate::commands::profile::name::ProfileName;

pub(super) enum Attempt {
    NoSwap,
    Blocked,
    Claimed,
    Swapped {
        from: ProfileName,
        linked: Option<String>,
        check: CheckNote,
    },
}

pub(super) fn run(
    ctx: &Ctx,
    state: &State,
    first: &mut Snap,
    m: &Measurement,
    out: &mut Sink,
    l: &mut RotateLedger,
    t: i64,
) -> Result<Attempt, ProfileError> {
    let Decision::Swap { to, .. } = &m.decision else {
        return Ok(Attempt::NoSwap);
    };
    let check = match target_check(ctx, first, to) {
        Ok(check) => check,
        Err(why) => {
            refuse_key(out, l, to, &why, t);
            note_live(l, first, t);
            return Ok(Attempt::Blocked);
        }
    };
    if let Some(n) = unproven_live(ctx, first) {
        let key = alert_key("excluded_unproven", Some(n));
        alert_once(out, l, &key, t, &msg::alert_excluded_unproven(n));
        return Ok(Attempt::Blocked);
    }
    let source = match &first.live {
        LiveId::Known(n) => Source::Profile(n.clone()),
        _ => Source::Adopt,
    };
    let linked = words::standing(&ctx.rs);
    ctx.identity_budget.claimed.take();
    let result = swap::swap_with(
        &ctx.store,
        &ctx.rs,
        &ctx.home,
        source,
        to,
        t,
        ctx.identity_reader(),
        Some(first),
        swap::Mover::rotator(m.seen.may_cross, ctx.settings.approve_account_moves),
        ctx.exchange.as_ref(),
    );
    if matches!(result, Err(ProfileError::RotateRefused(_)))
        && let Some(evidence) = ctx.identity_budget.claimed.take()
        && !exists(&ctx.rs.journal)
    {
        claimed::remember(ctx, state, first, to, *evidence, out, t);
        return Ok(Attempt::Claimed);
    }
    Ok(Attempt::Swapped {
        from: result?,
        linked,
        check,
    })
}
