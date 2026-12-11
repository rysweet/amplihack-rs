### A step stores no spend block on a stale login, and lines that name no login stay off the rotate log

Fixes [#3763](https://github.com/rysweet/amplihack-rs/issues/3763).

#### Fixed

- A `$HOME/.claude` step that writes to the running rotator's root, which
  is not its own, and finds no record of the live login under that root, now
  stores no block. Before, it fell back to the login recorded under its own
  root, which may be stale, and a spend block on that login lasted until the
  spend reset. The step prints
  `amplihack: <kind> not blocked on any login (live login unknown)` on its
  stderr.

#### Changed

- The lines for a limit with no login to name, a limit whose kind was not
  read, and a limit on one model with no login to name now go to the step's
  stderr only, never to the rotate log, so a run of failing steps does not
  fill the log. Each names no login the rotator could act on.
