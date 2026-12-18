### The rotator makes no blind move once other usage reads answered

Fixes [#3965](https://github.com/rysweet/amplihack-rs/issues/3965).

#### Fixed

- When a candidate's usage read answered in the cycle, the rotator no
  longer moves, unconfirmed, onto a candidate whose own read failed or
  answered HTTP 429, on that candidate's reading from an earlier cycle.
  Before, off a blocked login, a first target refused with a 20-minute-old
  reading of 0% was moved onto while the other targets read 98%. The cycle
  now stays, or gives its ALERT. The credit fallback's rules are unchanged:
  the refused candidate's room is unknown, which keeps the fallback out, so
  with `--credit-fallback` named the host also stays and alerts until that
  read answers.
- A live login whose sign-in ends within `--sign-in-end-margin` is no longer
  kept by the stay for the age of its reading when every read answers HTTP
  429. It keeps the last-resort move, as it is left whatever the swap
  reason.
- The `stay: <login> left only for the age of its reading` line is written
  only when the cycle ends with no move. Before, a cycle that held one
  candidate back and then moved, confirmed, onto the next wrote it before
  the swap line.
