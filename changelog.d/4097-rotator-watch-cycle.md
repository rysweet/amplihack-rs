### Login rotator: five faults of the watch cycle (#4097)

#### Fixed

- A usage reading made in a rotator's cycle is dated and recorded by the
  cycle's clock. In use that is the system clock, as before; a test with a
  fixed clock no longer depends on the seconds that pass (#4097).
- After an HTTP 429 on the live login, its last session, week and model week
  figures are carried to the time of the cycle at the highest rate seen. The
  age of the last reading alone no longer makes a swap due while the session
  has a rate. Without one, or with a week that has none and is within
  `--margin` of `--week-at`, the age limit stays, and the target needs more
  room than the live login was last seen to have (#4036).
- A swap after a limit event on the live login no longer waits for the cycle's
  additional read, and that read is one request: no `/usage` text run follows
  a request that gives no figures (#4045).
- A login whose week for a model was taken from a `/usage` text older than its
  reset comes back into use once a later text shows room (#4044).
- A stored model week that can have risen to `--week-at` writes no `ALERT`
  when `--overflow-ignores-model-week` names the model too and no login can be
  taken (#4043).

[#4097](https://github.com/rysweet/amplihack-rs/issues/4097),
[#4036](https://github.com/rysweet/amplihack-rs/issues/4036),
[#4045](https://github.com/rysweet/amplihack-rs/issues/4045),
[#4044](https://github.com/rysweet/amplihack-rs/issues/4044),
[#4043](https://github.com/rysweet/amplihack-rs/issues/4043)
