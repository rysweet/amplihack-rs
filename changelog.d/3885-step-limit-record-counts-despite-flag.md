### A recorded step limit on the live login makes a move due

#### Fixed

- A standing step limit record for a model on the live plan login makes a
  move due, even when `--overflow-ignores-model-week` names that model.
  Before, the flag dropped the record's spent week, and the watch kept a
  login on which steps of that model stopped at the limit.
- With `--models` naming a model, that model's spent week on the live plan
  login makes a move due whatever `--overflow-ignores-model-week` says.
- Such a move goes only to a plan login whose week for that model is below
  `--week-at`, a plan login above `--target-week-max` that is weekly room
  (#3860) included when no eligible plan login at or below the ceiling is
  room for the overflow rule. A plan login whose all-models week is between
  `--week-at` and `--target-week-max` is not taken, as before, and keeps the
  watch on the live login. With no target, the watch stays. While the live
  plan login is itself room, a plan login on which a named model's week
  would count once it is live is no target, so the rotator does not move
  onto a login it would leave again for the same model. Off a live login
  that is not room, with a credit login or the API key marked, such a login
  is kept out only where the rotator takes a plan login above the ceiling
  in the same cycle instead, and the host goes there directly. Where that
  login cannot be taken in that cycle, for example in another organisation
  the live login may not cross to, such a login stays a target ahead of
  overflow, as before. The live login has no room
  for that model, so the move may cross organisations as off a login spent
  on its week. The flag still keeps credit and
  pay-per-token logins and the `--credit-fallback` profile out for a named
  model's week. A live plan login stays out of overflow while its session
  and all-models week need no swap, or while its session is below
  `--session-at` and its all-models week is at or below `--target-week-max`.
  Above both, the live login is still weekly room above the ceiling (#3860)
  while its session is below `--session-at` and both windows are below
  100%, judged on its session and all-models week alone, with or without a
  counted model. The `--credit-fallback` profile judges the live login's
  room the same way, and the API key and a credit login whose session is at
  or above `--session-at` read the live login's eligibility on its session
  and all-models week too, and so does the default credit pointer's room
  test, so a named week alone writes no pointer, and the rotator's pointer
  ends at a cycle in which the live login has room on its session and
  all-models week, even with a named week at 100%. The pointer crosses
  organisations only where the session and all-models week alone may. Every
  plan login's regain time, the live one's included, is read on its session
  and all-models week: for the `--overflow-wait` test off a live plan login
  and off a credit login that cannot spend, for the test of a stored reset
  that has passed, and for the logins the ALERT names as regaining room. So
  a named model's reset neither starts nor ends that wait and hides no
  passed session reset, and a plan login read again for a passed reset is
  not rejected for a named model's week. Only what would enter overflow with
  no model week spent does so.
- When the live login's session or all-models week needs a swap on its own,
  the counted model's week does not narrow the move. The live login cannot
  serve that model, so it is read as having no room, as on a host without
  the flag: a move onto a plan login needs no margin and may cross
  organisations. That reading is for plan targets only, never for credits:
  a credit login, the API key and the default credit pointer in another
  organisation are reached only where the session and all-models week alone
  may cross. While
  its all-models week is at or below `--target-week-max`, the #3689 rule
  still keeps only a move onto a plan login with no model week at or above
  `--week-at`.
- When a week of a model the flag does not name makes the move due on its
  own, the counted model ranks plan logins with room for it first and
  removes none from the pool. Room for that model ranks ahead of the
  `--session-at` line, within the rotator's own target rules and within the
  organisation pool the move would use without the ranking.
- The move's `swap` line is followed by a line naming the model and why its
  week counted.
  ([#3885](https://github.com/rysweet/amplihack-rs/issues/3885))
