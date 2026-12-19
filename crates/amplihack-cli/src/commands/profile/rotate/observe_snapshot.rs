//! Trusted snapshot acquisition, separated from measurement and decisions.
use super::{Account, CandidateInput, Ctx, LiveId, LoginKind, Skip, Snap, identify, kind, pin};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, State};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{PLATFORM_TIER, tiers_detail};

pub fn snapshot(ctx: &Ctx, state: &State) -> Result<Snap, ProfileError> {
    let root = ctx.store.root();
    let live_read = ctx.identity_reader().oauth(&ctx.home.join(".claude"));
    let identity_cause = live_read.as_ref().err().copied();
    let trusted_live = live_read.ok();
    let mut identity_refusal = None;
    let ledger = ctx.rs.load_ledger()?;
    if let Some(l) = &ledger
        && let Some(raw) = l.live.as_deref()
    {
        let n = ProfileName::parse(raw)?;
        identity_refusal = match super::super::identity_claims::record(state, &n) {
            Ok(Some(rec)) if trusted_live.as_ref().is_some_and(|a| !rec.names(a)) => Some(format!(
                "{} {n}",
                super::super::swap_expect::ACCOUNT_MISMATCH
            )),
            Err(_) => Some(
                "trusted login identity: expected record is unreadable; repair it before retrying"
                    .into(),
            ),
            _ => None,
        };
    }
    let (mut live, proto) =
        identify::live_with(&ctx.store, &ctx.rs, &ctx.home, trusted_live.as_ref())?;
    // Only the file installed by the swap retains OAuth classification after
    // sign-out. A replacement or a legacy ledger keeps the platform path.
    let recorded_oauth = ledger.as_ref().is_some_and(|l| {
        l.live.is_some()
            && l.live_kind.is_none()
            && (l.login_identity.is_some() || l.account.is_some())
            && l.live_credentials.as_ref().is_some_and(|proof| {
                l.live.as_deref() == Some(proof.profile.as_str())
                    && super::super::login_identity::retained_file(&ctx.home.join(".claude"), proof)
            })
    });
    let home_no_oauth = !recorded_oauth
        && identify::login_kind(&ctx.home.join(".claude").join(CREDS)) == LoginKind::NoOAuth;
    // An ended read supplies no account. Only the retained ledger and inode
    // proof can name this file, and the swap repeats that proof under refresh locks.
    let mut ended_owner = None;
    if !home_no_oauth
        && identity_cause.is_some_and(crate::commands::profile::usage_direct::reason::ended_login)
    {
        match super::super::login_identity::Ended::read(
            &ctx.store,
            &ctx.rs,
            &ctx.home,
            ctx.identity_reader(),
        ) {
            Ok(ended) => {
                live = LiveId::Known(ended.owner);
                ended_owner = Some(ended.account);
            }
            Err(error) => identity_refusal = Some(error.to_string()),
        }
    }
    let liveness = (ctx.scan)(root);
    // Issue #2820: an unreadable process no longer hides every session;
    // only a process table that cannot be used does.
    let sees_sessions = liveness.supported();
    let unreadable = liveness.unreadable().to_vec();
    let counted = liveness.counted().cloned().unwrap_or_default();
    let live_name = match &live {
        LiveId::Known(n) => Some(n.clone()),
        _ => None,
    };
    // Issue #2218: the shared reader, so a private file that is invalid for
    // other settings still excludes, and an unreadable or unsafe one
    // excludes every profile.
    let exclude = crate::commands::profile::usage_cmd::exclude_list(root, |_| {})?;
    let live_excluded = live_name.as_ref().is_some_and(|n| exclude.contains(n));
    let (overflow, ignored) = tiers_detail(&ctx.store, Some(&ctx.home));
    let route = super::super::swap_check::credit_link_move::link_route;
    let route = route(ctx, &liveness, live_name.as_ref());
    let (linkable, link_refused) = match route {
        Some(Ok(n)) => (Some(n), None),
        Some(Err(refused)) => (None, Some(refused)),
        None => (None, None),
    };
    let input = CandidateInput {
        live: live_name.as_ref(),
        exclude,
        liveness,
        auto_switch: state.load_ledger()?,
        linkable: linkable.clone(),
    };
    let (mut candidates, mut skips) = identify::candidates(&ctx.store, &input)?;
    // Issue #3750: every stored OAuth login that is not excluded has its end
    // time read, a target or not, so a login a session runs on, or one that
    // is leased, hosting or parked, still gets its ALERTs. The skips before
    // these four are the live login, an excluded or refused profile, and one
    // with no OAuth login.
    let mut stored: Vec<ProfileName> = candidates.clone();
    stored.extend(
        skips
            .iter()
            .filter(|(_, why)| {
                matches!(
                    why,
                    Skip::SessionRunning | Skip::Leased | Skip::Hosting | Skip::Parked
                )
            })
            .map(|(n, _)| n.clone()),
    );
    // Only the marked API-key profile the tier uses is ever a target: the
    // others share its credential, and an unmarked one has no consent to
    // per-token billing (issue #1804). None of them is probed or treated as
    // a plan login, so a synthetic 0/0 never counts as plan room.
    let kinds = kind::Ctx::load(&ctx.store, Some(&ctx.home));
    let platforms = kinds.platform_profiles(&ctx.store);
    stored.retain(|n| !platforms.contains(n)); // the API key has no sign-in
    let marked = overflow
        .iter()
        .find(|e| e.tier == PLATFORM_TIER)
        .map(|e| &e.name);
    // On an API-key profile, no other one is a target: they share one
    // credential, so such a move would change nothing but the name.
    let on_key = home_no_oauth && live_name.as_ref().is_some_and(|n| platforms.contains(n));
    candidates.retain(|c| !platforms.contains(c) || (marked == Some(c) && !on_key));
    let unmarked: Vec<ProfileName> = platforms
        .into_iter()
        .filter(|p| marked != Some(p) && !ignored.contains(p))
        .collect();
    let detected_mark = marked
        .filter(|n| kinds.resolve_kind(&ctx.store, n).source != kind::KindSource::Override)
        .cloned();
    let (candidate_accounts, mut candidate_refusals) =
        super::super::revalidate::accounts_with(ctx, &candidates);
    candidates.retain(|n| {
        let readable = marked == Some(n)
            || candidate_accounts
                .iter()
                .any(|(c, a)| c == n && a.is_some());
        if !readable {
            // Issue #2378: a login only a fresh sign-in can renew is not an
            // unknown reading.
            let cannot_renew = candidate_refusals.iter().any(|(c, why)| {
                c == n && crate::commands::profile::usage_direct::reason::needs_sign_in(why)
            });
            let skip = if cannot_renew {
                Skip::NeedsSignIn
            } else {
                Skip::NoAccount
            };
            skips.push((n.clone(), skip));
        }
        readable
    });
    // Issue #3750: the API key has no sign-in, and an excluded login is never
    // read. A pinned rotator measures no usage; the end time is no usage, so
    // it is read while pinned as well, and the held cycle writes its ALERTs.
    let live_read = live_name
        .as_ref()
        .filter(|_| !live_excluded && !home_no_oauth);
    stored.sort();
    // No `claude` runs here: this runs with the rotate state lock held, so
    // only the cache is read. The cycle reads the rest once it has dropped
    // the lock (`sign_in_end::read_unlocked`).
    let sign_in_logins = super::super::sign_in_end::logins(live_read, &stored);
    let sign_in_ends = super::super::sign_in_end::cached(ctx, &sign_in_logins);
    let pin = pin::read(&ctx.rs);
    let (s, t) = (&ctx.settings, (ctx.now)());
    super::super::sign_in_end::leave_out(s, &sign_in_ends, t, &mut candidates, &mut skips);
    candidate_refusals.retain(|(n, _)| !candidates.contains(n));
    let linked_session = linkable.filter(|n| candidates.contains(n));
    Ok(Snap {
        account: trusted_live.as_ref().map(|a| a.key().to_string()),
        trusted_live,
        ended_owner,
        identity_refusal,
        identity_cause,
        candidate_refusals,
        candidate_accounts,
        live,
        proto,
        candidates,
        skips,
        sees_sessions,
        unreadable,
        counted,
        overflow,
        pin,
        ignored,
        unmarked,
        detected_mark,
        home_no_oauth,
        live_excluded,
        sign_in_ends,
        sign_in_logins,
        linked_session,
        link_refused,
    })
}

impl Snap {
    /// Issue #2218: the live login when a profile owns it and it is not in
    /// the auto-switch `exclude` list (`live_excluded`, the
    /// `config::excluded_from` rule this snapshot applied). Every reader
    /// that decides on, records or re-reads the live login's usage takes its
    /// name from here, so an excluded live login is never read again.
    pub fn measured_live(&self) -> Option<&ProfileName> {
        match &self.live {
            LiveId::Known(n) if !self.live_excluded => Some(n),
            _ => None,
        }
    }

    pub fn measured_account(&self, name: &ProfileName) -> Option<&Account> {
        if self.measured_live() == Some(name) {
            return self.trusted_live.as_ref();
        }
        self.candidate_accounts
            .iter()
            .find(|(candidate, _)| candidate == name)
            .and_then(|(_, account)| account.as_ref())
    }
}
