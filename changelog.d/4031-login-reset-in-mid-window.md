### A login reset before its window ends comes back into use

Fixes [#4031](https://github.com/rysweet/amplihack-rs/issues/4031).

#### Fixed

- Every cycle of `profile rotate watch` reads one plan login that it would
  otherwise leave unread for its kept reading: a login with a spent week, one
  without session room, or one with a first reading below its highest
  reading. It reads the one with the oldest reading. Before this, a login
  whose owner had its allowance reset in the middle of a window stayed unused
  until the window's stated end. The rule costs one more request to the usage
  endpoint in a cycle at most, and adds no timer, retry or setting. A read
  that fails, HTTP 429 included, leaves the kept reading as it was.
- A recorded limit on one model ends when a later reading of the login shows
  the model's week below `--week-at`, whether the limit stated a reset or not.
  A login that only such a record keeps out takes its turn in the same one
  read of a cycle, by its `/usage` text. Before this, a record with a stated
  reset stood until then, and a record with none ended at any week shown, a
  spent one included.
- A `/usage` text answer with a higher session than the last reading in the
  same session window, or with a later session window, is taken whole, so the
  live login's figures are followed after a reset although its week is lower.
  Before this, the answer was set aside as old.
- A direct reading with a lower all-models week than the last one, in the
  same window, removes the model figures from before it, in the stored usage
  and in the watch's memory, for a login with no highest reading in the ledger.
  Such a login is no longer left out for an old model figure after a reset.
- A login's highest reading in a window ends when two direct readings, made
  in two cycles, are both below it. One low reading alone does not end it.
  The login's stored model figures from before the first low reading go with
  it.
- The projection of the live login's use no longer counts readings from before
  a reset. Its week, a model's week and a session that fell are projected from
  the readings after it. Before this, the older figures hid the rise until they
  had left the series.
- The rotate log has a `reset:` line for each login whose reset was seen,
  naming what ended.
- The `unrecord:` line for a record that a reading ended now says that the
  model's week is below `--week-at`.
