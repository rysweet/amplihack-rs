### A due swap goes to the login that was read when an unread one then ranks first (#4103)

#### Fixed

- When the confirming read of the login rotator's first choice puts another
  login ahead, the cycle no longer stays only because it may not read that one
  as well. It takes the login it has read when that login still has the room a
  swap needs, and a `reread:` line of the rotate log names both logins. The
  number of reads is the same, and a move that is only an improvement still
  waits for the next cycle
  ([#4103](https://github.com/rysweet/amplihack-rs/issues/4103)).
- While the live login's reads answer HTTP 429, a newer reading of it that
  another command stores counts for its session and its weeks. Before, a week
  near `--week-at` in such a reading was not used, and the host could stay on
  the login for most of an hour. A figure that the status line stored can only
  raise the last good one, so writing an old figure again delays no move
  ([#4103](https://github.com/rysweet/amplihack-rs/issues/4103)).
