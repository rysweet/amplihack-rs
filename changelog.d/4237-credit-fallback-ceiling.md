### Plan rotation leaves the credit fallback at the week ceiling

Fixes [#4237](https://github.com/rysweet/amplihack-rs/issues/4237).

#### Fixed

- Above `--target-week-max`, `profile rotate` takes the named credit
  fallback on plan room only when no other plan login can take the work.
  When the fallback is live and its week reaches the ceiling, the next
  cycle moves to another plan login with room if one is available.
  This reduces the risk of spending credits between usage readings.
