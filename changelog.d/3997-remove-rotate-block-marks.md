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
- A session or week limit that names no model, met by a step on a plan
  login whose own model is known (#3994), hands on with the event the
  record of a limit on that model. The next cycle writes the record into
  `model_limits`, where it ends at the stated reset, held to the kind's
  window. Before this release that record was written only when a reading
  ended the step's block.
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

#### Known costs

These follow from storing nothing between cycles.

- **A spent credit login is called on every cycle that would move onto
  it.** While every plan login is full and a credit login's accepted-call
  check is not accepted (for example for a spend limit), each cycle that
  would move onto it makes one real `claude` call on it and passes it over.
  Nothing but `--interval` spaces those calls: with a plan reset four hours
  away, that is about 24 calls at the default 600 s and about 960 at 15 s.
  The calls stop when a plan login has room or the call is accepted. The
  call is evidence for that cycle's move, not a timed probe.
- **An API-key profile gets the same call before each move onto it.** Its
  login check shows only that a key is set, so a cycle that would move onto
  the API key first makes one accepted-call check on it, with the key in
  `~/.claude.json` or `~/.claude/settings.json` that the move would use.
  The call does not read the plan login live in `~/.claude`, so that
  login's ended refresh token does not keep the key out.
  An exhausted key then stays out on every such cycle, not only on the
  cycle that reads the key error, and steps waiting for room are not
  released onto it. The cost is the credit login's: one call on the key
  per cycle while it would be the target, billed a few tokens when
  accepted.
  The cycle that reads a step's key error passes the key over on that
  event alone and makes no call on it.
- **A step pinned to the API-key profile can start on a plan login.**
  Since #3990, a nested launch pinned to an overflow profile is started on
  a plan login that the auto-switch readings (`usage.json`) show with room.
  This change does not alter that, but with no stored mark nothing else
  holds such a step on the key: a stale reading with room sends it to the
  plan login.
- A limit hand-off is removed only by the cycle that decides on it. A cycle
  that stops first (hand-fix guidance, a live login it cannot use, an
  error) leaves the file for the next cycle and logs one `skip:` line.

#### Upgrade

Hosts with runs in flight can install this release. Ledgers that hold
`overflow_blocked` or `platform_block` still load, and the next save omits
both. Hand-off files written by an older release still load. Blocks that an
older step supervisor writes to the ledger are ignored. Older readers accept
a ledger without either field.
