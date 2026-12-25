### A reset that another process read first ends the login's old model week (#4125)

Fixes [#4125](https://github.com/rysweet/amplihack-rs/issues/4125).

#### Fixed

- When the allowance of a login was reset before its week ended and another
  command read the new week first, the running login rotator kept the login's
  model week from before the reset, often for hours, and wrote no `reset:` line.
  A direct reading that another process stored now counts as one of the
  rotator's own, once. The old model week ends in the first cycle that uses a
  direct reading of the new week, also in a rotator that has just started. A
  login with a recorded highest reading above the new week still needs two.
- A `/usage` text answer that shows a reset now also ends the old model week of
  a login for which the ledger holds no highest reading.
