### A step's limit that names no model keeps the step's model, and print-mode stops read their stop time again

#### Fixed

- A session or weekly limit message names no model. When a step on a plan
  login meets one and its own model is known, its block now states that
  model. When a reading ends the block, the rotator writes a record of a
  limit on that model on that login in its place, so the next step on the
  same model is not put back on the login. The record never outlives the
  block. The auto-switch readers keep such a block standing on a stored
  reading, since only the rotator's cycle writes the record. A block handed
  to a busy rotator is handed on with that record. A step that finds a
  block already standing on the login keeps its model as the same record,
  ending at that step's stated reset. That record holds only its model: a
  reading with room still ends the standing block, which states no model
  ([#3994](https://github.com/rysweet/amplihack-rs/issues/3994)).
- The `StopFailure` hook takes a print-mode stop's time from the last
  transcript line that carries a timestamp, not only from the last line.
  Current clients write untimed lines after the limit error, so such a stop
  was mostly not handed to the rotator. When a print-mode limit stop is
  still not handed on, the hook's `watch-lost` line names why:
  `no-stop-time`, `live-login-unknown` or `outgoing-login`.
