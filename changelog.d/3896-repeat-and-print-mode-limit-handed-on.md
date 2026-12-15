### A repeated or print-mode limit stop is handed to the rotator

#### Fixed

- The `limit-resume` hook now hands a usage-limit stop on the rotator's
  live login of a `~/.claude` session to `amplihack profile note-limit` in
  two more cases, by the same rules as before (the login was live at the
  start, the stop time is known, the stop was not on a login a swap had
  already left). One is a delivery the hook reads as a repeat of one it has
  seen, which still ends as `duplicate`. The other is a print-mode session,
  which still ends at once as `watch-lost` with `not-interactive`. Before,
  both ended before the hand-off, so a limit on one model met there left no
  model record, and the rotator kept a login whose week for that model was
  spent. `note-limit` keeps a record or block that already stands as it is,
  so a repeat adds no record and no block. For a limit that is not on one
  model, `note-limit` logs one rotate-log line saying the block stands, as
  it does for any stop handed on while one stands. A hand-off that cannot
  be started is logged as `limit-note-failed` before the run's own line.
  The resume decisions are unchanged.
- A print-mode session that runs as an attempt of a supervised recipe step
  hands nothing on. The supervisor records that step's limit itself, by
  the step's own model: a spend limit naming no model, met on a plan login
  by a step on one model, stays a limit on that model with no block
  (#3817), and a spend limit stating a window gets a block of that window's
  kind (#3702). `note-limit` cannot read the step's model and would have
  written a spend block on the whole login. The launcher starts each
  supervised attempt's Claude with `AMPLIHACK_STEP_SUPERVISED=1`, and the
  hook reads it; every other `amplihack` launch removes it, so a launch
  nested inside a supervised step does not inherit it.

Fixes [#3896](https://github.com/rysweet/amplihack-rs/issues/3896).
