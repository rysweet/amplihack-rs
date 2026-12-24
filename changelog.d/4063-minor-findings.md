### Minor findings from earlier reviews (#4063)

#### Upgrading and rolling back

An older `amplihack` cannot read a session registry in which any record holds
`XPIA_ENABLED`: `agent status`, `supervise` and `unregister` all fail.
`agent register` copies the variable from the session's environment without
being asked.

- After installing, restart `amplihack-agent-supervisor.service` and running
  supervised sessions.
- Before rolling back, while the new binary is still installed, run
  `amplihack agent unregister NAME` for each session that records the variable.

#### Changed

- `XPIA_ENABLED` is recorded for supervised sessions, so a resume keeps it.
- An unrecognised `XPIA_ENABLED` value is warned about on stderr and fails the
  `xpia_enabled` health check. The accepted values are unchanged.
- A Boolean `is_critical_code` in a decomposition is no longer turned into a
  string.

#### Fixed

- Autodrive accepts a repository owner with an underscore.
- A standing session's failed registry write is logged as `registry-failed`,
  not `superseded`.
- The install lock's waiting line is printed as soon as the lock is found held.
- `recipe guide --file` on a named pipe with no writer no longer hangs, and
  unreadable guidance entries are warned about.
- Guidance text with a delimiter after U+2028 or U+2029 is refused.
- Text from the update server has bidirectional controls removed.

[#4063](https://github.com/rysweet/amplihack-rs/issues/4063)
