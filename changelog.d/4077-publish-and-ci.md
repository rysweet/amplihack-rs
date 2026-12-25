### Safer workflow pushes and clearer CI readings

Part of [#4077](https://github.com/rysweet/amplihack-rs/issues/4077).

#### Fixed

- Feedback and cleanup pushes reject an alias that points to a different
  branch from the one chosen at setup. A failed merge stops the fix loop's
  example before it can report a successful push.
- Guidance can interrupt a pending CI read. Incomplete commit status
  results no longer appear green.
- Failed REST reads show redacted errors. Label and link diagnostics strip
  control characters.
- Generated PR bodies keep mentions separate from adjacent code spans and
  preserve fenced validation evidence.
