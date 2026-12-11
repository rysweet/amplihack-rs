### `profile switch` points launches at a credit login that has a session

#### Changed

- `amplihack profile switch <name>` on a credit login (marked `overflow=`,
  not an API-key profile) with a running session no longer refuses. It moves
  no login and sets no rotation pin; it writes the default pointer and the
  switch record, prints one line and exits 0. Launches that read the default
  pointer then use that profile's folder directly
  ([#3769](https://github.com/rysweet/amplihack-rs/issues/3769)).
- Its ledger record has outcome `pointed`, not `switched`. `~/.claude` keeps
  the login it had, so the record claims no capacity and no room and keeps
  any ALERT: usage-limit waits on `$HOME/.claude` and the limit-resume hook
  do not wake on it.
- Such a switch is still refused, with the `(leased)`, `(hosting)` or
  `(parked)` reason, when auto-switch also holds that login. A pin from an
  earlier switch is kept, and a second line names it.
- Where running sessions cannot be seen (every system but Linux), every
  credit login takes this path. Plan logins with a running session are still
  refused, and the rotator still does not move onto such a login.
