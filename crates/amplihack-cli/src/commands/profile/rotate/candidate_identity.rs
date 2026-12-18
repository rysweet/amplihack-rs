//! Candidate identity reads honor persistent sign-in state before renewal.
use super::super::cycle::Ctx;
use super::super::identify::Account;
use crate::commands::profile::name::ProfileName;

/// The accounts of [`super::super::observe::Snap::candidate_accounts`], and why a read failed.
type CandidateReads = (
    Vec<(ProfileName, Option<Account>)>,
    Vec<(ProfileName, &'static str)>,
);

/// The trusted account bound to each candidate's login, for
/// [`super::super::observe::Snap::candidate_accounts`], and the cause of each failed read, for
/// [`super::super::observe::Snap::candidate_refusals`]. Compared and logged by cause, never by account.
///
/// Issue #2378: a candidate whose token has expired is renewed once first,
/// through `ctx.refresh`, unless the run is read-only (`--dry-run`). The
/// expiry is compared in epoch milliseconds from the cycle's UTC clock.
/// Issue #3968: a token that lapses after that clock was taken, before its
/// read, gets the same one renewal ([`super::super::login_identity::Reader::oauth_renewed`]).
pub fn accounts_with(ctx: &Ctx, candidates: &[ProfileName]) -> CandidateReads {
    let mut accounts = Vec::with_capacity(candidates.len());
    let mut refusals = Vec::new();
    let renew = (!ctx.read_only).then_some((ctx.store.root(), ctx.refresh));
    let now_ms = (ctx.now)().saturating_mul(1000);
    let ledger = ctx.rs.load_ledger().ok().flatten();
    for n in candidates {
        let read = match ctx.store.verify_profile_dir(n) {
            Ok(dir)
                if ledger
                    .as_ref()
                    .is_some_and(|l| super::super::needs_sign_in::blocked(l, n.as_str(), &dir)) =>
            {
                // Keep missing-token transition reporting for preserved OAuth
                // files. Both refusals leave the marked login ineligible and
                // avoid renewal; the marker must not turn a once-only token
                // alert into an identity-refusal alert on every watch cycle.
                use crate::commands::profile::usage_direct::reason;
                if super::super::login_identity::trusted_token_present(&dir)
                    == Err(reason::NO_TOKEN)
                {
                    Err(reason::NO_TOKEN)
                } else {
                    Err(reason::SIGN_IN_ENDED)
                }
            }
            Ok(dir) => ctx.identity_reader().oauth_renewed(&dir, renew, now_ms),
            Err(_) => Err(super::super::login_identity::DIR_NOT_PRIVATE),
        };
        match read {
            Ok(account) => accounts.push((n.clone(), Some(account))),
            Err(cause) => {
                accounts.push((n.clone(), None));
                refusals.push((n.clone(), cause));
            }
        }
    }
    (accounts, refusals)
}
