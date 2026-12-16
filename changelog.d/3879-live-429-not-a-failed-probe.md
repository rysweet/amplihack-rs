### A live usage read that answers HTTP 429 is not a failed probe

Fixes [#3879](https://github.com/rysweet/amplihack-rs/issues/3879).

#### Fixed

- The rotator no longer counts a live usage read that answers HTTP 429 as a
  failed live probe, and such a read never causes the failed-probe swap. A
  read declined under the retry deadline an earlier 429 set is treated the
  same way. Before, three 429 answers in a row moved the host off a live
  login with room onto one with less. A standing block, a step's limit stop
  or a spend-limit report still moves the host, and other failed live probes
  count as before.
- Two live logins keep the old count. On the `--credit-fallback` profile,
  which records no plan block, a 429 read counts as a failed live probe, so
  the host still moves to a plan login with room on the third. A live login
  whose sign-in ends within `--sign-in-end-margin` is still left during a
  run of 429 answers: the sign-in end move now also takes the place of the
  threshold swap a failed live probe gives. A threshold swap on a measured
  live reading, and a `projected` swap made on the last known reading near
  the session threshold, are unchanged and stay due.
- On both of those logins, after a live 429 the move is made unconfirmed on
  the target's last good reading, with no read
  ([#3734](https://github.com/rysweet/amplihack-rs/issues/3734)): a login
  that has to be left counts as one that cannot run. On any other live plan
  login a 429 read leads to no such move, and the host stays with no read.
