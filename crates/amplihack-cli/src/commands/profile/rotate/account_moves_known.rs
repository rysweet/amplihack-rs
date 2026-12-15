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

/// A `login:<account>:<org>` key as written, checked as [`key_of`] checks
/// one.
fn key_of_text(s: &str) -> Option<String> {
    let (account, org) = s.strip_prefix("login:")?.split_once(':')?;
    key_of(account, org)
}

/// The keys of the accounts a parsed `.claude.json` names: its
/// `oauthAccount`, and each entry of `knownAccounts`, read as an array or an
/// object whose entries are account objects or keys. An entry without an
/// account uuid or an organization gives no key; any other shape is passed
/// over.
pub fn config_keys(v: &Value) -> Vec<String> {
    let mut keys: Vec<String> = v
        .get("oauthAccount")
        .and_then(key_of_object)
        .into_iter()
        .collect();
    let entry = |e: &Value| match e {
        Value::String(s) => key_of_text(s),
        other => key_of_object(other),
    };
    match v.get("knownAccounts") {
        Some(Value::Array(items)) => keys.extend(items.iter().filter_map(entry)),
        Some(Value::Object(map)) => {
            for (k, e) in map {
                keys.extend(entry(e).or_else(|| key_of_text(k)));
            }
        }
        _ => {}
    }
    keys.sort();
    keys.dedup();
    keys
}
