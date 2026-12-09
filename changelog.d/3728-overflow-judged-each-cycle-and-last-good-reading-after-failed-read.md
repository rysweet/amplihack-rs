### Judge an overflow login every cycle and use a plan login's last good reading when its read fails

#### Fixed

- A move onto a credit login now passes over one whose per-model week is
  at or above `--week-at`, model-limit records included, unless every such
  model is named in `--overflow-ignores-model-week`. Plan targets already
  met this rule. Before, a credit login whose week for one model was spent
  could be chosen, and sessions on that model met their limit there.
- A live credit login is judged in every cycle as a live plan login is: its
  session against `--session-at`, its weeks against `--week-at`, and its
  projected session. At a threshold it is left for the plan login with the
  most room, else for the next credit login below `--session-at`. Each
  cycle that stays on credits writes one `overflow: staying on` line with
  the reason, naming the plan logins passed over. Before, the line was
  written only in the first cycle on credits, and a full credit session
  never led to a move.
- Each plan login counted as not measured is named with why on the lines
  that name it: the candidate skip, with the process that holds a running
  session, a passed reset that was not read again, or the label of a read
  that said nothing and the answer of the cycle's test call.
- When a plan login's read in the cycle fails, for example with HTTP 429,
  and the reading the rotator kept of it was taken after its windows'
  stated resets and shows room, the cycle makes one test call on it before
  passing it over. An accepted call lets `overflow-out`, plan-room and
  upgrade moves take it on that reading, under the guards of due moves:
  the reading is at most five hours old and later than the login's last
  departure, its per-model weeks are known with none at or above
  `--week-at`, and it shows no more use than a live login that can still
  run. A usage-history point taken before a reset that has passed is no
  longer used as a last good reading.
- A swap taken on a reading without a fresh read now writes its swap
  record from the reading the decision used. Before, the log read
  `swap record not written: <login> has no finite measured reading`.
- A `watch` cycle reads the live login, then the candidates one at a time
  in candidate order, and stops at the first one confirmed with room. A
  target read in the cycle is not read again before the swap. With 40
  logins and the first login with room third in order, a cycle makes 4
  usage reads where it made 41. No delay, timer, poll or retry is added.
  The one-shot `rotate` and `--dry-run` read every login, as before
  ([#3728](https://github.com/rysweet/amplihack-rs/issues/3728)).
