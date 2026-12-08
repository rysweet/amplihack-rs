### Keep the rotator from reading a spent login again before its week resets

#### Fixed

- A `watch` rotator does not read a login again while the last reading it
  took of the login shows a week spent and that week's stated reset is
  still to come. A week is spent at 100% or above `--target-week-max`, or
  when a per-model week is at 100% for a model not named in
  `--overflow-ignores-model-week`. Every session and all-models window the
  reading reports must also reset later, and the login must still be logged
  in to the account the reading was taken under. Before, an interval cycle
  read every login, so most reads on a busy fleet went to logins that could
  not be chosen. A week at exactly the ceiling is not spent, because the
  target rule can still choose the login.
- The cycle decides on the kept reading, which the confirmation reads again
  before any swap to the login. The first cycle at or after the reset of the
  reading's session or all-models window, or the reset of the last of its
  spending windows, reads the login once, and the new reading replaces the
  kept one. A per-model week's reset ends the skip only when no other
  spending window is left. No timer, retry, poll or setting is involved. The
  live login, credit logins, a login with no kept reading and a login whose
  spending week has no stated reset are read in every cycle, and
  `amplihack profile usage`, the one-shot `rotate` and `--dry-run` read
  every login on request.
- On the `cycle` line, a candidate decided on a reading kept from an earlier
  cycle, in an event cycle or for a spent login, carries `,cached=<n>s`, the
  age of that reading, and the cycle writes the `wake: read` line. While a
  spent login is skipped, the rotator's usage history entries list it as
  unknown once its kept reading is over 300 seconds old
  ([#3716](https://github.com/rysweet/amplihack-rs/issues/3716)).
