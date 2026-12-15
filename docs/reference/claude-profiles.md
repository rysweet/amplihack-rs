# Claude profiles: the rotator after an install

This page covers how the background login rotator
(`amplihack profile rotate watch`) behaves when `amplihack install` or
`amplihack update` replaces the amplihack binary (issue #2339). The full
rotator reference is in [Profile Command Reference](profile-command.md).

## Following an install

`amplihack install` and `amplihack update` publish a new binary behind the
same link, `~/.local/bin/amplihack`, and never rewrite the file a running
process uses. Neither of them restarts a rotator. Without the switch
described below, a running rotator keeps the old binary until it stops,
whether by `rotate stop`, by its supervisor or by an error. A later launch
with autostart on starts a rotator only when none is running, so it does
not replace one on the old binary.

On Linux the rotator follows the install itself. At the top of each watch
cycle, before it reads anything, it compares its own running image with the
path it tracks. When they differ, it replaces itself with the installed
binary, with the same process id and the same arguments, and carries on
from the next cycle. Nothing is restarted by install or update.

Before the switch, the rotator runs the installed binary once, as a child,
with its own arguments and the hidden flag `--check-args`. That child
parses the arguments, resolves the settings and exits, with no cycle and no
self-heal. The rotator switches only when the child exits with status 0.
If the installed binary does not accept the arguments, for example an
older build installed over one that added a flag the rotator was started
with (such as `--credit-fallback`), or a build that does not know
`--check-args`, the rotator logs one line, keeps running the binary it
has, and `rotate status` tells you to restart it. The child's error is
written to `rotate.err`.

The rotator tracks only the published link, `~/.local/bin/amplihack`, and
only when, at the moment the watch starts, that link is the binary the
rotator is running. It never tracks its own `argv[0]`.

`rotate start` launches the watch through the path of the binary that ran
it, so a rotator started from a development checkout or a `~/.cargo/bin`
build has that build's path as `argv[0]`. Such a rotator tracks nothing: it
does not re-execute when the build is rebuilt (cargo writes that file in
place, with no atomic rename to protect a half-written binary), and it does
not switch to the installed binary. `rotate status` tells you to restart it.
If you point `~/.local/bin/amplihack` at a build directory yourself, the
rotator follows that link like an installed one, and a rebuild in place is
not protected either.

## Rules

- The switch happens only between cycles. No state lock is held and no swap
  or journal write is in progress.
- The process id stays the same, so `rotate.pid`, the rotation owner marker
  and a systemd unit's main process stay valid, and no second rotator can
  start.
- The arguments stay the same, `--spawned` and `--supervised` included, and
  `argv[0]` is the published link, so `ps` shows the path the rotator
  follows. The environment and working directory are inherited, and the
  profile root the rotator runs on is set in the environment for the new
  binary, so the root stays however the watch was started.
- The rotate ledger and swap records on disk are not touched. State kept
  only in memory is lost, as in a manual restart. So after each switch the
  rotator writes each standing `ALERT:` line once more (for example a
  login with no token) and starts its count of failed live reads again.
  A reader of `rotate.log` that counts alerts sees one more of each per
  install.
- The rotator runs the tracked path, never its own old image. The link is
  resolved once, so the check and the switch run the same file. The file
  must be an executable regular file owned by the user that other users
  cannot write; otherwise it counts as missing.
- When the installed binary is missing or not executable, the rotator logs
  one line, keeps running the binary it has, and `rotate status` reports
  `none installed`. Nothing retries; the next cycle checks again.
- When a usage read or a token refresh is still running, the switch waits
  for the next cycle.
- A stop requested before the switch ends the rotator instead. A SIGTERM or
  SIGINT that arrives after that last check and before the new binary has
  set up its handlers ends the rotator and leaves a stale pid file. That
  interval is the new binary's start-up: loading, argument parsing and
  settings resolution.
- The new binary skips the start-up self-heal, the framework re-stage other
  commands run when the install stamp differs from the binary's version.
  An install switches the link before it writes the stamp, so a re-stage
  there would wait for the install to finish or run an install inside the
  rotator. `amplihack profile rotate start` and every launch still run it.
- An installed binary that passes the check and still fails later in its
  start-up ends the rotator, because the old image has been replaced;
  `rotate status` then reports it as `stale`.
- When the check fails, or the switch itself fails, the rotator logs it
  once, stops following
  the installed binary, removes its follow claim from `rotator.json` and
  keeps running. It does not try again, even after a later install. Status
  then tells you to restart it, and the restarted rotator follows again.
  The failed attempt leaves SIGPIPE ignored, as it was, so a `claude` that
  closes its input early during a later usage read is an error the rotator
  handles, not a signal that ends it.

The rotator records the path it follows in its start-up record
(`rotator.json`: capability `follows_install` and field `follows`). Older
readers ignore both.

## Status

`amplihack profile rotate status` prints a `binary:` line after `pid:`:

| Value            | Meaning                                                                    |
| ---------------- | -------------------------------------------------------------------------- |
| `-`              | No rotator runs.                                                           |
| `current`        | The rotator runs the installed binary.                                     |
| `replaced`       | The rotator follows the link and the link has changed: it switches at its next cycle. |
| `differs`        | The rotator runs another binary and does not follow the link: it was started from another build, or its check or switch failed. The line gives the restart command. |
| `none installed` | There is no executable installed binary to compare with. The line names the link; the rotator keeps its binary. |
| `unknown`        | The host has no `/proc`, so nothing can be compared.                       |

The line is read for the rotator that the `rotate:` and `pid:` lines
report, so the three agree: when `rotate:` is `stale`, `binary:` is `-`.
Status compares the rotator with `~/.local/bin/amplihack` only, and never
with the binary that runs `status`, so a missing link never reads
`current`.

The line reads `replaced` only when the rotator's `rotator.json` records
that it follows that same link and no check or switch has failed.

`amplihack install` prints one note when a rotator on another binary runs.
It reads the same record: a rotator that follows the link is said to
switch at its next cycle, and any other is given the restart command.

## macOS and other hosts without `/proc`

The rotator cannot read its own image without `/proc`, so it tracks nothing
and never switches. `rotate status` reports `binary: unknown` with the
restart command. After an install or update, restart the rotator:

```sh
amplihack profile rotate stop && amplihack profile rotate start
```

## Rotators started before this change

A rotator started from a binary built before issue #2339 does not follow
installs. Restart it once with the command above; from then on it follows
each install.
