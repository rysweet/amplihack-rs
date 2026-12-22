### An old `/usage` text answer no longer makes a busy login look less used

Part of [#3431](https://github.com/rysweet/amplihack-rs/issues/3431).

#### Fixed

- A `/usage` text answer for the live login is stale when its session or
  all-models week is one point or more below the last reading with no later
  reset. It is read again once, as a stale cached figure is. A second such
  answer counts as a failed read, so the projection from the last figures
  applies.
- The model weeks of a `/usage` text run that is older than the direct
  reading are not taken as read in the cycle, for the live login or for a
  target.
- In one window a lower figure for a model no longer replaces a higher one.
  The higher one stays with its own time, and the cycle line shows its age.
- The session and all-models figures of an old text answer no longer replace
  the stored ones whose windows are still open, so the answer is not kept as
  the newest reading.
