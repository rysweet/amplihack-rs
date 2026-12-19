### The rotator stores no block marks

Fixes [#3997](https://github.com/rysweet/amplihack-rs/issues/3997).

#### Removed

- The rotate ledger fields `overflow_blocked` and `platform_block`.
- The `profile usage` marks `blocked until <time>`, `overflow, blocked until
  <time>` and `blocked: the API key until <time>`, and the JSON fields
  `overflow_blocked_until` and `api_key_blocked`.
- The `blocked logins:` line of `profile rotate status`, and the
  `(blocked until <time>)` and `(blocks unknown)` suffixes on its `overflow:`
  and `api key:` lines.
- The rotate log lines about blocks: the spend-limit and API-key `ALERT`
  lines naming `blocked until`, the step lines about writing or keeping a
  block, the `unblock:` lines, the pin and target lines naming a block, the
  dry-run `would block` line, and the `wake: reset` line.
- `amplihack profile overflow clear <name>` and
  `amplihack profile overflow clear --platform`. There is nothing to clear.

#### Changed

- A limit that names no model, met by a step, the stop hook,
  `profile note-limit` or an API-key error, is handed to the next rotate
  cycle as one file in `rotate/handoff/`. That cycle counts the login as
  having no room, moves off it at most once, removes the file and logs one
  `limit:` line naming the login and the kind of limit. Later cycles decide
  from readings only. Limits that name one model are recorded as before.
- A login is passed over only for its reading (spend limit, a full session
  or week, a full week for a model, or a stored full window whose reset is
  still ahead), a limit handed on in the same cycle, or a call declined in
  the same cycle.
- The credit pointer and the credit fallback name a credit login only after
  a call on it was accepted in the same cycle. A declined call keeps the
  login out for that cycle and clears a pointer held on it.
- A step on a credit login that meets a spend limit takes the same wait as
  on a plan login: until the login changes, or until the rotator measures
  room on the live login after the limit.

#### Upgrade

Hosts with runs in flight can install this release. Ledgers that hold
`overflow_blocked` or `platform_block` still load, and the next save omits
both. Hand-off files written by an older release still load. Blocks that an
older step supervisor writes to the ledger are ignored. Older readers accept
a ledger without either field.
