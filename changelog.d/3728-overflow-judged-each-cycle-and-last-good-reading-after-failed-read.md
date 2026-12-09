### Judge an overflow login every cycle and use a plan login's last good reading when its read fails

#### Fixed

- A move onto a credit login now passes over one whose per-model week is
  at or above `--week-at`, model-limit records included, unless every such
  model is named in `--overflow-ignores-model-week`. Plan targets already
  met this rule. Before, a credit login whose week for one model was spent
  could be chosen, and sessions on that model met their limit there.
- A credit target is judged by the session line a plan target meets. A
  move onto credits takes the first credit login by tier whose session is
  below `--session-at`; one at or above the line is taken only when no
  plan login is eligible and no credit login is below the line, and its
  swap line then ends `; no login below --session-at had room; credit
  target at or above --session-at`. The API key still comes after every
  credit login. Before, the first credit login by tier was taken whatever
  its session, so a login at 95% was chosen over one at 40%.
- A live credit login is judged in every cycle as a live plan login is: its
  session against `--session-at`, its weeks against `--week-at`, and its
  projected session. At a threshold it is left for the next credit login
  below `--session-at`, else for the plan login with the most room, which
  is then at or above the line. Each cycle that stays on credits writes one
  `overflow: staying on` line with the reason, naming the plan logins
  passed over. Before, the line was written only in the first cycle on
  credits, and a full credit session never led to a move.
- Each plan login counted as not measured is named with why on the lines
  that name it: the candidate skip, with the process that holds a running
  session, a passed reset that was not read again, or the label of a failed
  read and the answer to the cycle's test call.
- When a plan login's read in the cycle fails, for example with HTTP 429,
  and the reading the rotator kept of it was taken after its windows'
  stated resets and shows room, the cycle makes one test call on it before
  passing it over. An accepted call lets `overflow-out`, plan-room and
  upgrade moves take it on that reading, under the guards of due moves:
  the reading is at most five hours old and later than the login's last
  departure, its per-model weeks are known with none at or above
  `--week-at`, and it shows no more use than a live login that can still
  run. A usage-history point taken before a reset that has passed is not
  used as a last good reading when a reading the watch kept of the login
  states that reset. The usage history records no session reset, so after
  a restart, until a read of the login succeeds, such a point is still
  used.
- The third failed live probe in a row swaps off the live login within
  `--hold` of the last swap too, and that swap line ends `; hold ended:
  live probe of <login> failed <k> times in a row`. Before, the hold kept
  the cycle on a login whose probe kept failing and logged `stay: live
  probe failed; held after last swap`.
- A swap taken on a reading without a fresh read now writes its swap
  record from the reading the decision used. Before, the log read
  `swap record not written: <login> has no finite measured reading`.
- An `overflow-in` move onto a credit login whose figures come from the
  reading the watch kept is made only after the cycle reads that login,
  and is decided again on what the read finds. This covers a move decided
  after the cycle stopped reading candidates and a move off a live credit
  login on its projected session. A read that says nothing, HTTP 429
  included, leaves the credit login out as a target for the cycle. Before,
  such a move could take a credit login on a kept reading that showed its
  session below `--session-at` when it was already above it.
- The `wake: read` line says why the cycle read no further candidate:
  `after a confirmed candidate`, `as the decision needed no credit login`,
  `after a read answered HTTP 429`, `after the cycle's deadline passed` or
  `after a stop request`. The last three are written even when every
  candidate left had a kept reading.
- A `watch` cycle reads the live login, then the candidates one at a time,
  and decides as soon as it has what the decision needs: at the first
  candidate confirmed with room, after the last plan login and before any
  credit login, or when no candidate is left. The order follows the
  readings the watch kept: logins whose windows have reset since, then
  those with room, most room first, then those it has no reading of, then
  those without room, then credit logins by tier. A plan login whose kept
  reading shows its session at or above `--session-at`, or a week spent,
  is not read until the reset that reading states; one skipped for its
  session alone is not recorded as spent in the usage history, since its
  week can have room. A stay on a credit
  login below its thresholds reads no credit login. A move onto the API
  key, and with the API key live a stay on it or a move to a plan login
  at or above `--session-at`, is made only after the walk has read the
  credit logins left, which come before it. The walk reads no
  further after a request answers HTTP 429, after the cycle's one deadline
  (shared by every read of the cycle), or once a stop is requested. A read
  declined under the login's own saved retry deadline sends no request, so
  it does not end the walk: the login is unknown, labelled `HTTP 429 (usage
  retry deadline not passed)`. A candidate the walk did not reach after
  such an early end, and that has no kept reading, is unknown, labelled
  `not read after HTTP 429`, `not read by the cycle's deadline` or `not
  read after a stop request`, so the API key is not taken and
  `--overflow-wait` waits for it, as for a read still running at the
  deadline before. Such a credit login is not a target, so after an early
  end the API key can still be taken while it is unread. No test call is
  started after a stop request, and the walk starts none once the deadline
  has passed; a test call it starts is given only the time left before
  that deadline. A cycle woken by an event
  does not read the logins with no bound account. A target read in the
  cycle is not read again before the swap. With 40
  logins and the first login with room third in order, a cycle makes 4
  usage reads where it made 41. When no login has room the walk can still
  read every plan login whose kept reading does not rule it out, for
  example in a watch that has just started. Until the watch has read a
  login, it takes the first login with room in this order, so `--dry-run`,
  which reads every login, can name another target. No delay, timer, poll
  or retry is added. The one-shot `rotate` and `--dry-run` read every
  login, as before
  ([#3728](https://github.com/rysweet/amplihack-rs/issues/3728)).
