### `move-resume` goes on past the account menu and its confirmation screen

#### Fixed

- After a rotator login move, `move-resume` now walks the account menu one
  key at a time to `Continue, and don't ask again` (else `Copy to <account>
  and continue`) and answers the confirmation screen with `Continue`. Dim
  options and unknown screens get no keys
  ([#3850](https://github.com/rysweet/amplihack-rs/issues/3850),
  [#3852](https://github.com/rysweet/amplihack-rs/issues/3852)).
- After a copy, the session's hook records move to its new conversation id
  ([#3852](https://github.com/rysweet/amplihack-rs/issues/3852)).
- A move deferred while the session was idle is answered when the menu
  shows at the next prompt, however many draws typing that prompt took. A
  pane that cannot be watched at the deferral is logged with the reason.
  A named pipe left by a hook that was killed while it watched is removed
  by the next hook.
  Before any key, the hook checks again that
  auto-switch is on and that the move still qualifies.
- Rotator moves to or from a credit login now count as the rotator's own
  moves ([#3851](https://github.com/rysweet/amplihack-rs/issues/3851)).
