### A login that cannot serve moves to the nearest plan login again

#### Fixed

- Off a live login that cannot serve, a credit login that cannot spend or
  the API key while its block stands, the rotator no longer raises the
  ALERT and stays when no plan login has session room by the margin. The
  live login already declines every call, so staying served nothing
  ([#3758](https://github.com/rysweet/amplihack-rs/issues/3758)).
- Off a credit login that cannot spend, the order is: a plan login with
  session room; then, while the overflow wait holds, a usable credit login
  below `--session-at`; then the best plan login below 100% of both
  windows; then, only when no plan login is below 100% and the wait holds,
  a credit login at or above `--session-at` or the API key; then the plan
  login that regains capacity first. The API key is never taken while a
  plan login below 100% of both windows is eligible.
- Off the API key while its block stands, the order is: a plan login with
  session room; a usable credit login below `--session-at`; the best plan
  login below 100% of both windows; a credit login at or above
  `--session-at`, only when no plan login is below 100%; then the plan
  login that regains capacity first. A credit login at or above
  `--session-at` would meet its own session limit as soon as the plan
  logins below 100% do, and it costs money.
- The swap line of such a move names the live login's state and the way
  taken.
- `overflow-out` off a working credit login or the API key without a block,
  and every move off a working login, still take only a plan login with
  session room ([#1906](https://github.com/rysweet/amplihack-rs/issues/1906)).
