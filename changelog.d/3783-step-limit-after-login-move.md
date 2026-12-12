### A step's limit is no longer booked to a login that was moved out during the attempt

#### Fixed

- A `$HOME/.claude` step booked a limit to the login live when its attempt
  started, even when the host login moved while the attempt ran. A running
  session takes the account moved into `~/.claude`, so a credit login's
  spend limit was written as a weekly-limit block on plan logins that had
  room, and kept them out of rotation for six days
  ([#3783](https://github.com/rysweet/amplihack-rs/issues/3783)).
- The step now reads the live login and the swap record again at the
  limit. When a swap record was written during the attempt, the live login
  differs from the one at the start, or the live login cannot be read, it
  writes no block, writes the existing unattributed line, and waits as for
  an unknown login. A step whose login did not move books its limit as
  before.
