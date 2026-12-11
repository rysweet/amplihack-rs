### The rotator no longer swaps between two nearly spent logins

#### Fixed

- Every move onto a plan login, for any reason (`threshold`, `projected`,
  `plan-room`, `failed-probe`, also off a live credit login, an upgrade, the
  model-week move, `overflow-out`, and the ways off the API key or a credit
  login that cannot spend), now takes only a login whose session is below
  `--session-at` and at or below `--session-at` minus `--margin`. Before,
  release 1.2.338 moved from a login at 91% to one at 93%, and 50 seconds
  later back to the first at 94%, and a login at 100% moved to one at 98%
  or 99%, whose calls were declined at once
  ([#1906](https://github.com/rysweet/amplihack-rs/issues/1906)).
- A `threshold` or `projected` swap that the live login's session makes due
  also takes only a login whose session is below the live login's, whatever
  either login's week. A swap the week alone makes due is exempt and moves
  to any login that meets the rule above and the week rules.
- When no login has that room, the rotator stays on the live login and
  writes one `stay:` line per stay with the next session reset it knows, or
  the overflow rules move it to a credit login.
- When a swap is due, a `watch` cycle reads every plan login once before it
  chooses, and chooses by the ranking. Before, it took the first confirmed
  login in its read order, even one nearly spent, and left the others
  unread. A new `wake: swap due` line says how many plan logins it read and
  why the target won. A plan login whose kept reading, in its session
  window that is still open, already shows no session room is not read
  again, so the later cycles of a stay with no target room read the live
  login and only the logins that may have gained room, whatever made the
  swap due.
- A credit login or the API key no longer moves onto a plan login at 93% or
  94% under `--session-at 95 --margin 3`, nor onto one at or above
  `--session-at`; it stays, moves to another credit login, or raises the
  ALERT. The order and rules of the credit logins are otherwise unchanged.
