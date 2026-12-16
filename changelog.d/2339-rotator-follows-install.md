### Running rotator follows an install

#### Fixed

- A running login rotator (`amplihack profile rotate watch`) no longer keeps
  the old binary after `amplihack install` or `amplihack update`. On Linux,
  at the top of each cycle it compares its own image with the published
  link it tracks. When the link has changed and no usage read or token
  refresh is in flight, it runs the installed binary once with its own
  arguments and the hidden flag `--check-args`, and replaces itself with
  that binary only when the check exits with status 0. The pid, arguments
  and rotate ledger are kept. When the check or the exec fails, it logs one
  line, keeps running its old binary and stops following until it is
  restarted. `profile rotate watch` skips the start-up self-heal.
- `amplihack profile rotate status` prints a `binary:` line: `current`,
  `replaced` (switches at its next cycle), `differs` (needs a restart),
  `none installed`, or `unknown` on a host without `/proc`, such as macOS.
  The note `amplihack install` prints for a rotator on another binary says
  whether it switches by itself or needs a restart.
- Each switch writes the standing `ALERT:` lines once more, as a manual
  restart does.
  ([#2339](https://github.com/rysweet/amplihack-rs/issues/2339))
