### Profile switches keep the full rotate ledger across builds

Fixes [#4157](https://github.com/rysweet/amplihack-rs/issues/4157).

#### Fixed

- When a different build runs the rotator, `profile switch` keeps the incoming login's identity and file details. After the hold is released, the rotator can verify and record a missing account and swap away when due.
