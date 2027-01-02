### Plan rotation leaves the credit fallback at the week ceiling

Fixes [#4237](https://github.com/rysweet/amplihack-rs/issues/4237).

#### Fixed

- Above `--target-week-max`, `profile rotate` takes the named credit
  fallback on plan room only when no other plan login can take the work.
  When the fallback is live and its week reaches the ceiling, the next
  cycle moves to another plan login with room if one is available.
  At the ceiling the rotator skips a move it would immediately reverse.
  A forecast alone no longer spends credits: a live login with room as
  measured is left for the fallback only when the plan rules would take it as
  a target (no limit event, plan room, able to last to the next move, and not
  handing the work straight back). That move is logged and recorded as a move
  onto plan room, with reason `projected`.
  When a measured move is due and the live login cannot last, the rotator
  checks plan room above the ceiling before spending credits, even without
  a marked overflow profile.
