### A `profile switch` pin no longer holds the host on a login that cannot serve

#### Fixed

- A pin written by `profile switch NAME` held every rotate cycle on the
  pinned login even after that login hit its spend limit, so every session
  on the host stopped until someone ran `profile switch --none`. The pin is
  now not followed while the pinned login, or a different live login it
  would hold, cannot serve: it has a standing block in the ledger (a spend,
  credit, session or week limit, or another recorded limit), or its stored
  reading in `usage.json` shows the five-hour or seven-day window at 100%
  with the stated reset still ahead. The cycle logs one
  `skip: pin on <name> not followed: ...` line, then measures and decides as
  if no pin were set. `--dry-run` and `rotate status` say the same. The pin
  file is never changed, so the pin holds again once the block or full
  window has ended, on whichever login is then live; `rotate status` names
  that login when it is not the pinned one. A ledger or `usage.json` that
  cannot be read leaves the pin holding as before
  ([#3981](https://github.com/rysweet/amplihack-rs/issues/3981)).
