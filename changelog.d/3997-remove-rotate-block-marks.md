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

#### Known costs (open decisions)

These follow from storing nothing between cycles. They are bounded and
left for the maintainer to accept or change.

- **A spent credit login is called on every cycle.** While every plan login
  is full and a credit login's accepted-call check is declined (for
  example by a spend limit), each cycle makes one real `claude` call on it
  and passes it over. Nothing but `--interval` spaces those calls: with a
  plan reset four hours away, that is about 24 calls at the default 600 s
  and about 960 at 15 s. The calls stop when a plan login has room or the
  call is accepted. Issue #3997 forbids an interval probe; this check runs
  only when a cycle would move onto the login, but it does recur with the
  interval.
- **An exhausted API key is re-entered after one cycle.** A key error from a
  step keeps the API-key profile out for the cycle that reads it. The
  cycle after that decides from readings, and the API key has none that
  shows the error: its login check confirms only that a key is set. So when
  no plan login has room, that cycle moves onto the key again, steps that
  were waiting are released onto it and refused, and each refusal hands on
  a new event. `tests/qa/issue-3997-no-block-marks.sh` case C runs three
  cycles of this loop and prints the moves and the number of calls that
  reached the key. With one waiting step at `--interval 15` it showed the
  live login moving onto the key and off it on alternate cycles (`swap
  live->console reason=overflow-in`, then the step's refusal, then `swap
  console->live reason=overflow-out`): three moves and two refused calls in
  three cycles. Until a plan login has room, each pair of cycles costs two
  moves of `~/.claude` and one refused call for every step released while
  the key is live.
- A limit hand-off is removed only by the cycle that decides on it. A cycle
  that stops first (hand-fix guidance, a live login it cannot use, an
  error) leaves the file for the next cycle and logs one `skip:` line.

#### Upgrade

Hosts with runs in flight can install this release. Ledgers that hold
`overflow_blocked` or `platform_block` still load, and the next save omits
both. Hand-off files written by an older release still load. Blocks that an
older step supervisor writes to the ledger are ignored. Older readers accept
a ledger without either field.
