### A step's limit that names no model keeps the step's model, and print-mode stops read their stop time again

#### Fixed

- A session or weekly limit message names no model. When a step on a plan
  login meets one, states a reset and its own model is known, it hands the
  rotator a record of a limit on that model with the limit itself. The
  rotator's next cycle writes the record, so the next step on the same model
  is not put back on the login once its windows show room. The record ends
  at the stated reset, held to the kind's window and to seven days
  ([#3994](https://github.com/rysweet/amplihack-rs/issues/3994); with
  [#3997](https://github.com/rysweet/amplihack-rs/issues/3997), no block is
  written for it).
- The `StopFailure` hook takes a print-mode stop's time from the last
  transcript line that carries a timestamp, not only from the last line.
  Current clients write untimed lines after the limit error, so such a stop
  was mostly not handed to the rotator. When a print-mode limit stop is
  still not handed on, the hook's `watch-lost` line names why:
  `no-stop-time`, `live-login-unknown` or `outgoing-login`.
