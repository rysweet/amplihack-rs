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
