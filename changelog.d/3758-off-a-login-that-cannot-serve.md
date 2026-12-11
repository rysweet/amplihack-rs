### A login that cannot serve moves to the nearest plan login again

#### Fixed

- Off a live login that cannot serve, a credit login that cannot spend or
  the API key while its block stands, the rotator no longer raises the
  ALERT and stays when no plan login has session room by the margin. After
  a credit login below `--session-at` and the API key, it takes a plan
  login with session room, else the best plan login below 100% of both
  windows, else the plan login that regains capacity first. The live login
  already declines every call, so staying served nothing
  ([#3758](https://github.com/rysweet/amplihack-rs/issues/3758)).
- On these ways a credit login at or above `--session-at` comes after the
  plan logins below 100% of both windows and before the plan login that
  regains first: it would meet its own session limit as soon as they do,
  and it costs money.
- The swap line of such a move names the live login's state and the way
  taken.
- `overflow-out` off a working credit login or the API key without a block,
  and every move off a working login, still take only a plan login with
  session room ([#1906](https://github.com/rysweet/amplihack-rs/issues/1906)).
