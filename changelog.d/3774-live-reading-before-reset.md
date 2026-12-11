### The rotator reads the live login again when its reading predates a reset or a switch

#### Fixed

- A cycle no longer finds a swap due on the live login from a reading taken
  before that login's session reset. A full reading was never checked for a
  passed reset, so a status-line reading at 100% from before the reset
  reached the decision as current
  ([#3774](https://github.com/rysweet/amplihack-rs/issues/3774)). The live
  login is now read again, once in the cycle, when a window at its
  threshold has a reset that has passed, as plan logins already are
  (#3558).
- A live reading at 100% with no stated reset is read again before a swap
  is found due.
- The first cycle after `profile switch` or `profile switch --none` reads
  the live login again, whatever the age of its cached reading. Both
  commands set a new optional ledger field, `switch_reread`, which the
  record of the first cycle whose read succeeds clears. `switch --none`
  sets it only after the pin is removed, creates no ledger where there is
  none, and a ledger it cannot read or write gives a warning on stderr
  rather than keeping the rotation hold in place.
- When that read fails and the reset has passed, the old window's figures
  are not taken as high-use evidence, so the cycle does not swap on them.
