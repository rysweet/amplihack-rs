//! Issue #3887: the most bytes a rotate state file may hold, worked out from
//! the rotate ledger's fields at their limits.
//!
//! The ledger is written by `serde_json::to_vec_pretty`: two spaces of
//! indent per level, one member per line as `"key": value,` and a newline.
//! Each term below is an upper bound on the bytes one entry of a field takes
//! in that form, with every number at its longest (20 characters, as
//! `-9223372036854775808` and `18446744073709551615` are), every name at
//! [`NAME`] bytes and every free text escaped at two bytes a byte. The sum
//! is rounded up to the next power of two, which leaves room for a field
//! added later at a small size.
//!
//! `ledger_bound_holds_a_ledger_at_every_limit` in `tests_issue_3887.rs`
//! saves a ledger with every per-profile field at its limit and checks the
//! file is within [`MAX_STATE`] and loads again.

use super::model_limit::MAX_MODEL_LIMITS;
use super::{MAX_ACCOUNT, MAX_BLOCKS, high_water};
use crate::commands::profile::rotate::hand_fields::{MAX_GUIDANCE_LINE, MAX_GUIDANCE_LINES};
use crate::commands::profile::rotate::plan_room::no_room::MAX_PROFILES;
use crate::commands::profile::rotate::spend_blocks::MAX_KIND;
use crate::commands::profile::rotate::swap_back::MAX_ENTRIES as MAX_SWAPPED_AWAY;

/// The longest profile name (`valid_live_name`: at most 64 bytes of
/// `[A-Za-z0-9._-]`, none of which JSON escapes).
const NAME: u64 = 64;
/// An `i64` or a `u64` at its longest: 20 characters.
const INT: u64 = 20;
/// An `f64` as serde_json writes it at its longest, such as
/// `-2.2250738585072014e-308`: 24 characters.
const FLOAT: u64 = 24;
/// `false`.
const BOOL: u64 = 5;
/// The longest model noun is `Sonnet` (6 bytes); 16 leaves room for another.
const MODEL: u64 = 16;
/// The longest top-level or record key, `home_unreadable_since` (21 bytes)
/// and `login_files_left_out` (20), with room.
const KEY: u64 = 24;

/// A quoted string of `n` bytes that JSON does not escape.
const fn plain(n: u64) -> u64 {
    n + 2
}

/// A quoted string of `n` bytes, each of which may be escaped to two.
const fn escaped(n: u64) -> u64 {
    2 * n + 2
}

/// One member line, `"key": value,` and a newline, at `indent` spaces.
const fn member(indent: u64, key: u64, value: u64) -> u64 {
    indent + plain(key) + 2 + value + 2
}

/// The line that opens an object or array member, `"key": {`, counted as a
/// member with a one-byte value.
const fn open(indent: u64, key: u64) -> u64 {
    member(indent, key, 1)
}

/// The line that closes it, `},` and a newline.
const fn close(indent: u64) -> u64 {
    indent + 3
}

/// One array element, `value,` and a newline.
const fn item(indent: u64, value: u64) -> u64 {
    indent + value + 2
}

/// A profile name as an array element at `indent`.
const fn name_item(indent: u64) -> u64 {
    item(indent, plain(NAME))
}

/// `login_files`, per profile: `oauth`, `size`, `mtime`, `live` and
/// `swapped_at` at indent 6 under the name at indent 4. 240 bytes.
const LOGIN_FILE: u64 = open(4, NAME)
    + member(6, 5, BOOL)
    + member(6, 4, INT)
    + member(6, 5, INT)
    + member(6, 4, BOOL)
    + member(6, 10, INT)
    + close(4);

/// `needs_sign_in`, per profile: `dev`, `ino`, `size`, and `modified` as a
/// two-number array. 278 bytes.
const NEEDS_SIGN_IN: u64 = open(4, NAME)
    + member(6, 3, INT)
    + member(6, 3, INT)
    + member(6, 4, INT)
    + open(6, 8)
    + 2 * item(8, INT)
    + close(6)
    + close(4);

/// `lost_login` and `login_files_left_out`, per profile: a name at indent 4.
/// 72 bytes.
const LIST_NAME: u64 = name_item(4);

/// `no_room.profiles`, per profile: a name at indent 6, one level deeper.
/// 74 bytes.
const NO_ROOM_NAME: u64 = name_item(6);

/// `overflow_blocked`, per block: `at`, `until`, and `reason` and `kind`,
/// each a limit-kind token of at most `MAX_KIND` bytes. 255 bytes.
const OVERFLOW_BLOCK: u64 = open(4, NAME)
    + member(6, 2, INT)
    + member(6, 5, INT)
    + member(6, 6, plain(MAX_KIND as u64))
    + member(6, 4, plain(MAX_KIND as u64))
    + close(4);

/// `sign_in_end_alerts`, per login: `end`, `days`, `margin`. 161 bytes.
const SIGN_IN_END: u64 =
    open(4, NAME) + member(6, 3, INT) + member(6, 4, BOOL) + member(6, 6, BOOL) + close(4);

/// `model_limits`, per record, with each record under its own login:
/// `at`, `until`, `stated`, `credit` at indent 8. 245 bytes.
const MODEL_LIMIT: u64 = open(4, NAME)
    + open(6, MODEL)
    + member(8, 2, INT)
    + member(8, 5, INT)
    + member(8, 6, BOOL)
    + member(8, 6, BOOL)
    + close(6)
    + close(4);

/// One peak of `high_water`: `used` and `resets_at` under `session` or
/// `aggregate_week` (14 bytes). 121 bytes.
const PEAK: u64 = open(6, 14) + member(8, 4, FLOAT) + member(8, 9, INT) + close(6);

/// `high_water`, per login: two peaks. 324 bytes.
const HIGH_WATER: u64 = open(4, NAME) + 2 * PEAK + close(4);

/// `swapped_away`, per login: a name and a time. 94 bytes.
const SWAPPED_AWAY: u64 = member(4, NAME, INT);

/// `guidance`, per line: up to `MAX_GUIDANCE_LINE` bytes, escaped. 2056
/// bytes.
const GUIDANCE_LINE: u64 = item(4, escaped(MAX_GUIDANCE_LINE as u64));

/// The fields that hold an account-like value of at most `MAX_ACCOUNT`
/// bytes: `account`, `alert`, `advisory_alert`, and the three of
/// `login_identity`. 6 x 678 = 4068 bytes.
const ACCOUNTS: u64 = 6 * member(6, KEY, escaped(MAX_ACCOUNT as u64));

/// Every other scalar member, each at most a key and a name: `version`,
/// `live`, `since`, `swapped_at`, `live_login_at`, `previous`,
/// `home_unreadable_since`, `live_kind`, `switch_reread`; `last_cycle`'s
/// five; `hand_suspect`'s two; `live_credentials`' three;
/// `ended_observation`'s five; `platform_block`'s four; `no_room`'s `at`
/// and `until`. 30 members, counted as 32 x 102 = 3264 bytes.
const SCALARS: u64 = 32 * member(6, KEY, plain(NAME));

/// The ledger's braces, and the line that opens and the line that closes
/// each top-level field and each nested record. 48 such pairs, counted as
/// 48 x 46 = 2208 bytes.
const FRAMING: u64 = 48 * (open(6, KEY) + close(6));

/// The per-profile and per-entry fields at their caps: 256 x 736, 256 x 416,
/// 64 x 245, 16 x 324, 16 x 94 and 16 x 2056, 350,176 bytes.
const PER_ENTRY: u64 = MAX_PROFILES as u64
    * (LOGIN_FILE + NEEDS_SIGN_IN + 2 * LIST_NAME + NO_ROOM_NAME)
    + MAX_BLOCKS as u64 * (OVERFLOW_BLOCK + SIGN_IN_END)
    + MAX_MODEL_LIMITS as u64 * MODEL_LIMIT
    + high_water::MAX_ENTRIES as u64 * HIGH_WATER
    + MAX_SWAPPED_AWAY as u64 * SWAPPED_AWAY
    + MAX_GUIDANCE_LINES as u64 * GUIDANCE_LINE;

/// The most bytes a rotate state file, the ledger, journal or pin, may hold:
/// [`PER_ENTRY`] plus the fixed fields, rounded up to the next power of two.
/// 359,716 bytes of fields, so 512 KiB.
pub(crate) const MAX_STATE: u64 = (PER_ENTRY + ACCOUNTS + SCALARS + FRAMING).next_power_of_two();

// Every other reader of the ledger must accept any ledger the rotator writes.
const _: () = assert!(MAX_STATE <= amplihack_utils::rotator_status::MAX_LEDGER_BYTES);
