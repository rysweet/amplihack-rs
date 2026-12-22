### A login reset before its window ends comes back into use

Part of [#4031](https://github.com/rysweet/amplihack-rs/issues/4031).

#### Fixed

- Every cycle of `profile rotate watch` reads one plan login that it would
  otherwise leave unread for its kept reading: a login with a spent week, one
  without session room, or one with a first reading below its highest
  reading. It reads the one with the oldest reading. Before this, a login
  whose owner had its allowance reset in the middle of a window stayed unused
  until the window's stated end. The rule costs one more request to the usage
  endpoint in a cycle at most, and adds no timer, retry or setting. A read
  that fails, HTTP 429 included, leaves the kept reading as it was.
- A login's highest reading in a window ends when two direct readings, made
  in two cycles, are both below it. One low reading alone does not end it.
  The login's stored model figures from before the first low reading go with
  it.
- The rotate log has a `reset:` line for each login whose reset was seen,
  naming what ended.
