//! Issue #3916: the accounts whose moves are approved. The set is the union
//! of every profile's own account record ([`known_keys`]) and the accounts
//! each config folder's `.claude.json` already knows ([`config_keys`]): a
//! host's config may know only a few of the accounts its profiles hold, and
//! a profile's account may be in no config at all.

use super::{Skip, key_of, login_key};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::expected;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::store::ProfileStore;
use serde_json::Value;

/// The sorted keys of every profile in `store` with a usable record
/// ([`expected::lookup`]) whose account and organization can be keyed
/// ([`key_of`]), whatever its kind, tier, organization or exclusion.
/// [`Skip::Root`] when the root cannot be listed or its state opened.
pub fn known_keys(store: &ProfileStore) -> Result<Vec<String>, Skip> {
    let names = store.list().map_err(|_| Skip::Root)?;
    let state = State::new(store.root()).map_err(|_| Skip::Root)?;
    let mut keys: Vec<String> = names
        .iter()
        .filter_map(|n| ProfileName::parse(n).ok())
        .filter_map(|n| expected::lookup(&state, &n).ok().flatten())
        .filter_map(|r| key_of(&r.account, r.org.as_deref()?))
        .collect();
    keys.sort();
    keys.dedup();
    Ok(keys)
}

/// The key of an account object as Claude Code writes one, read as
/// `identify` reads an `oauthAccount` block ([`Account::from_block`]).
fn key_of_object(v: &Value) -> Option<String> {
    login_key(&Account::from_block(v)?)
}

/// The keys of the accounts a parsed `.claude.json` names: its
/// `oauthAccount`, and each account of `knownAccounts` in each of its
/// organizations. Claude Code writes `knownAccounts` as an object keyed by
/// the account uuid, each value holding `organizations`, an object keyed by
/// the organization uuid. Each pair is checked as [`key_of`] checks one; an
/// entry of any other shape is passed over.
pub fn config_keys(v: &Value) -> Vec<String> {
    let own = v.get("oauthAccount").and_then(key_of_object);
    let known = v.get("knownAccounts").and_then(Value::as_object);
    let listed = known.into_iter().flatten().flat_map(|(account, entry)| {
        let orgs = entry.get("organizations").and_then(Value::as_object);
        orgs.into_iter()
            .flat_map(|o| o.keys())
            .filter_map(move |org| key_of(account, org))
    });
    let mut keys: Vec<String> = own.into_iter().chain(listed).collect();
    keys.sort();
    keys.dedup();
    keys
}
