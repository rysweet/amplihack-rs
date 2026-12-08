### Let a due swap take a candidate on its recent reading when every reading of the cycle fails

#### Fixed

- A `watch` rotator on a live login with a recorded spend block, or another
  due swap, now moves to a candidate whose read in the cycle failed, for
  example with HTTP 429, on that candidate's recent last good reading, when
  the reading the watch kept of the candidate reported no per-model week.
  Before, such a candidate was rejected as unknown and the rotator stayed on
  the blocked login until a cycle read the candidate again. A login at 0% of
  its week reports no per-model week, so nothing was stored for it, and the
  due swap took its per-model weeks as unknown.
- The kept reading counts only when the rotator made it, it has figures,
  and it was taken no earlier than the reading the decision used. The existing
  bounds apply unchanged: the reading is at most five hours old and later
  than the candidate's last departure or damping, and a stored per-model
  week or model-limit record at or above `--week-at` still rejects the
  candidate. The swap line gives the reading's age in
  ` unconfirmed (HTTP 429, reading <n>s old)`. A swap that is not due still
  needs a fresh reading, and the one-shot `rotate`, which keeps no reading,
  stays as before. No setting is added
  ([#3724](https://github.com/rysweet/amplihack-rs/issues/3724)).
- While the live login can still run and every reading of the cycle
  fails, an unconfirmed swap no longer takes a candidate whose reading
  shows more session or week use than the live login's reading. When the
  live login's own read fails too, the comparison uses its last good
  reading: the newer of the reading the watch holds of it and its
  usage-history point, at most five hours old. Before, a
  `threshold` or `projected` swap could move to a candidate at a higher
  session and week on a reading taken before the 429 replies. When every
  candidate shows more use, the rotator stays
  ([#3724](https://github.com/rysweet/amplihack-rs/issues/3724)).
