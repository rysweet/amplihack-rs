### A rotator swap of the shared login ends a step's usage-limit wait, and a swap onto a full login starts that login's own wait

#### Fixed

- A rotator cycle that moves onto a marked overflow login, or stays on one,
  now records the login's room (`last_cycle.live_room`) as whether a spend
  block stands on it, the test the swap record already uses. Before, a
  credit login in use, which reads 100% of its plan week, was recorded with
  no room, so a step waiting on a usage limit was never woken by the move
  and slept to its old login's reset.
- A step on `~/.claude` whose login the rotator swaps to a login it records
  with no room no longer waits on silently for the old login. That wait ends
  with `end reason=login full`, which earns no retry, and a wait for the new
  login starts at once. Its recipe-log `account=` names the new login and
  its `limit=` the limit the rotator's swap record read on it. It keeps the
  old wait's deadline, or the reset the rotate ledger records for the new
  login when that is sooner, and ends when the rotator records room for it
  or moves in a login with room. An unreadable rotate ledger still keeps the
  wait as before.

#### Changed

- Every usage-limit wait `start` line, on stderr and in the recipe log, ends
  with two new fields: `limit=` (`session`, `weekly`, `spend`, `credits` or
  `unknown`) and `ends_on=` (`reset_or_room`, `room` or `login_change`).
  The fields are appended after `bound=`; a reader that matches a whole line
  needs the new form.
