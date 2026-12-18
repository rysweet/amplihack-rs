### The rotator makes no blind move once other usage reads answered

Fixes [#3965](https://github.com/rysweet/amplihack-rs/issues/3965).

#### Fixed

- When a candidate's usage read answered in the cycle, the rotator no
  longer moves, unconfirmed, onto a candidate whose own read failed or
  answered HTTP 429, on that candidate's reading from an earlier cycle.
  Before, off a blocked login, a first target refused with a 20-minute-old
  reading of 0% was moved onto while the other targets read 98%. The cycle
  now stays, or gives its ALERT. With `--credit-fallback` named and no other
  plan login with room, the host moves onto the fallback instead.
- While the live login has no room, a plan login whose own usage read failed
  in the cycle (HTTP 429, transport, a busy retry lock, out of time, or a
  probe error, from the server or on this host), or that the confirmation
  deadline left unread, no longer keeps the credit fallback out, by the
  maintainer's rulings on
  [#3967](https://github.com/rysweet/amplihack-rs/pull/3967): neither is
  evidence of room. A cycle that stays on the fallback for want of plan room
  follows the same rule, so it stays on credits. Any other plan login the
  cycle did not read still keeps the fallback out, and while the live login
  can run every plan login of unknown room does.
- A live login whose sign-in ends within `--sign-in-end-margin` is no longer
  kept by the stay for the age of its reading when every read answers HTTP
  429. It keeps the last-resort move, as it is left whatever the swap
  reason.
- The `stay: <login> left only for the age of its reading` line is written
  only when the cycle ends with no move. Before, a cycle that held one
  candidate back and then moved, confirmed, onto the next wrote it before
  the swap line.
