### A running rotator switches to the binary that install or update publishes

Fixes [#2339](https://github.com/rysweet/amplihack-rs/issues/2339).

#### Fixed

- On Linux, a running `amplihack profile rotate watch` whose binary is the
  published `~/.local/bin/amplihack` re-executes that link at the top of
  its next cycle after `amplihack install` or `amplihack update` replaces
  it. The pid, the arguments, the profile root and the rotate ledger stay
  the same. It waits while a usage read or token refresh is in flight, and
  a stop requested first ends it instead.
- A rotator started from another build, such as a development checkout,
  follows nothing and never re-executes, even when that build is rebuilt.

#### Added

- `amplihack profile rotate status` prints a `binary:` line: `-`,
  `current`, `replaced` or `unknown` (no `/proc`, as on macOS). A replaced
  rotator is said to switch at its next cycle only when its `rotator.json`
  records that it follows that same link and no switch has failed;
  otherwise the line gives the restart command. A missing or
  non-executable installed binary reads as `replaced` and names the link.
