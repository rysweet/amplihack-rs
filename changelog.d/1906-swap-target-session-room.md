### The rotator no longer swaps between two nearly spent logins

#### Fixed

- A `threshold` or `projected` swap off a live plan login that can still
  run now takes only a plan login whose session is below `--session-at` by
  at least `--margin`, and below the live login's session, whatever either
  login's week. This holds when the week alone made the swap due.
  Before, release 1.2.338 moved from a login at 91% to one at 93%, and 50
  seconds later back to the first at 94%
  ([#1906](https://github.com/rysweet/amplihack-rs/issues/1906)).
- When no login has that room, the rotator stays on the live login and
  writes one `stay:` line per stay with the next session reset it knows.
- When a swap is due, a `watch` cycle reads every plan login once before it
  chooses, and chooses by the ranking. Before, it took the first confirmed
  login in its read order, even one nearly spent, and left the others
  unread. A new `wake: swap due` line says how many plan logins it read and
  why the target won. A plan login whose kept reading, in its session
  window that is still open, already shows no session room is not read
  again, so the later cycles of a stay with no target room read the live
  login and only the logins that may have gained room.
- Under the rule above, `--week-at` moves a live plan login with a low
  session only to a login with a lower session still; with none, it stays
  until its session reaches `--session-at` or its week fills.
- A move off a used-up or blocked live plan login, a `plan-room` move
  included, also takes only a plan login whose session is below
  `--session-at` by at least `--margin`. Before, a login at 100% moved to
  one at 99%, whose calls were declined at once. With no such login, the
  rotator stays, or the overflow rules move it to a credit login.
- `failed-probe` moves and the credit-login rules are unchanged.
