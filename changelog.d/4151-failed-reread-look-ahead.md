### The rotator no longer waits out a limit on a login it cannot read afresh

Fixes [#4151](https://github.com/rysweet/amplihack-rs/issues/4151).

#### Fixed

- When the re-read of the live login fails or answers with older figures,
  `profile rotate` projects from the readings it holds as far ahead as after a
  good reading. Before, it projected only to the cycle's clock, so a login
  rising quickly towards `--session-at` was kept until it met its limit. A rise
  projected to reach `--session-at` exactly at the next read counts, and a
  target's session is compared with the last held reading of the open window,
  not with the figure the rotator rejected.
- Every swap off a login with a limit event in the cycle reads
  `reason=limit-event` and ends with which limit, including a move onto a
  credit login or the API key. Before, it read `reason=threshold`,
  `overflow-in` or another reason, and some lines did not name the limit.
