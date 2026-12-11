### A spend limit on the live overflow login is blocked in the running rotator's ledger, and a week-only reading counts as room

Fixes [#3755](https://github.com/rysweet/amplihack-rs/issues/3755).

#### Fixed

- A `$HOME/.claude` step declined by a spend limit now reads the login it
  started on under the root it writes the block to, the running rotator's
  root, and falls back to its own store root. Before, when the two roots
  differed, the step named no login and wrote no block, so the rotator kept
  the spent overflow login live.
- Every path that stores no block now writes a line with a fixed reason: no
  login to name, a limit kind not read, a block that already stands, a
  ledger gone since the check, and an unattributed limit on a host with no
  ledger.

#### Changed

- A plan login whose stored reading has a week below 100% and no session
  figure now counts as having room in the capacity summary, and as a last
  good stand-in in the rotator's target choice, whether or not the reading
  carries the "no session limit" flag. A direct or stored probe already read
  such a login as a session of 0%, so the decision to leave overflow is
  unchanged. A failed reading still does not count as room.
