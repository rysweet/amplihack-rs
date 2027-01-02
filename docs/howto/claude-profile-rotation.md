---
title: How to Rotate Claude Logins Automatically
description: Rotate and switch Claude logins with credential-bound ownership checks.
doc_type: howto
review_schedule: as-needed
---

# How to Rotate Claude Logins Automatically

`amplihack profile rotate` keeps the default Claude login in `~/.claude` on
an eligible account with capacity, preferring the live login's organisation.
It measures every
[login profile](claude-profiles.md) with
[`profile usage`](claude-profiles.md#check-usage-across-profiles), and when the
account in `~/.claude` is close to its session or weekly limit it moves a
better profile's login into `~/.claude` and puts the outgoing login back in the
profile it came from.

The rotator normally moves only to a login that has room now. A login above
95% of its week is chosen only as a last resort before credits. See
[When a swap happens](#when-a-swap-happens).

[Organisation affinity](../reference/profile-organisation-affinity.md)
restricts selection before ranking: the rotator crosses to another
organisation only when nothing in its own qualifies and the live login has no
room, has week use at or above `--week-at`, is on credits, or has failed its
probe (three times in a row when nothing else makes the move due). Upgrade
moves never make a confirmed crossing; an unknown organisation is not a
crossing, so missing metadata never keeps a session on an overflow login. The
rotate log and `rotate status` distinguish confirmed crossings from unresolved
affinity. A session stopped at a limit receives the warning with the resume
that follows the swap, read from the swap record; a stop that does not end in
a resume gets none.

Use it when you run plain `claude` (no `CLAUDE_CONFIG_DIR`) and have several
profiles. [Auto-switch](claude-profiles.md#switch-accounts-automatically) is
the separate feature that swaps logins inside sessions started with
`amplihack claude --profile`. Both use the same on/off toggle and the same
state lock, so they never move logins at the same time.

Rotation and manual switching identify each login from trusted evidence
bound to that login. Running sessions can rewrite `~/.claude.json`; its
`oauthAccount` is display state and cannot establish ownership. A stale
session account does not block an otherwise authorized swap or trigger
recovery, even after the recovery grace period ends. See
[Rotation login identity](../reference/profile-command.md#rotation-login-identity).

The exact flags, files, exit codes and log lines are in the
[`profile rotate` reference](../reference/profile-command.md#rotate).

## Contents

- [Before you start](#before-you-start)
- [Preview a rotation](#preview-a-rotation)
- [Rotate once](#rotate-once)
- [Switch to a login by hand](#switch-to-a-login-by-hand)
- [First login of a new host](#first-login-of-a-new-host)
- [Run rotation in the background](#run-rotation-in-the-background)
- [Start the rotator automatically](#start-the-rotator-automatically)
- [Run the rotator under a service manager](#run-the-rotator-under-a-service-manager)
- [See who turned rotation off](#see-who-turned-rotation-off)
- [Which root the rotator uses](#which-root-the-rotator-uses)
- [Change the thresholds](#change-the-thresholds)
- [When a swap happens](#when-a-swap-happens)
- [Before a sign-in ends](#before-a-sign-in-ends)
- [Recover an ended live sign-in](#recover-an-ended-live-sign-in)
- [When live usage stops changing](#when-live-usage-stops-changing)
- [When the live login cannot be measured](#when-the-live-login-cannot-be-measured)
- [When probes fail](#when-probes-fail)
- [When the host is heavily loaded](#when-the-host-is-heavily-loaded)
- [Remove logs left by old usage probes](#remove-logs-left-by-old-usage-probes)
- [Which profiles can take over](#which-profiles-can-take-over)
- [Read the log](#read-the-log)
- [Resume sessions stopped by a usage limit](#resume-sessions-stopped-by-a-usage-limit)
- [See how much capacity is left](#see-how-much-capacity-is-left)
- [When no account has capacity](#when-no-account-has-capacity)
- [Use usage credits when every plan login is exhausted](#use-usage-credits-when-every-plan-login-is-exhausted)
- [Move from the tmux prototype](#move-from-the-tmux-prototype)
- [Where a login with no profile goes](#where-a-login-with-no-profile-goes)
- [Swap refused](#swap-refused)
- [Recovery](#recovery)
- [Use an API key as the last resort](#use-an-api-key-as-the-last-resort)
- [Live default and duplicate logins](#live-default-and-duplicate-logins)
- [Limits](#limits)

## Before you start

You need:

- Linux. On other systems see [Limits](#limits).
- At least two profiles, each logged in, created with
  `amplihack profile add <name>` and `amplihack profile login <name>`.
- A login in `~/.claude`, made with plain `claude` and `/login`, or moved
  there from a profile with `amplihack profile switch <name>`; see
  [First login of a new host](#first-login-of-a-new-host).
- `~/.claude` and the profile root (`$AMPLIHACK_CLAUDE_PROFILE_ROOT`, then
  the root saved by `amplihack profile root`, by default
  `~/.amplihack/claude-profiles`) on the same filesystem. The examples on this
  page use a root saved as `~/.claude-profiles`.

Check that every profile reports usage:

```bash
amplihack profile usage
```

```
PROFILE      WEEK             W-RESET      SESSION           S-RESET     STATE
spare        █░░░░░░░░░  12%  10-20 09:00  ░░░░░░░░░░   0%   -           ok
personal     ███░░░░░░░  35%  10-22 02:00  ██░░░░░░░░  20%   10-18 15:00 ok
work (live)  ████░░░░░░  41%  10-21 18:00  ████████░░  88%   10-18 13:00 ok
times: Europe/London
order: rotator pick (most room in the worse of session and week, then name)
```

The rows are sorted by the rotator's headroom, most room first, and
`(live)` marks the login in `~/.claude`. Overflow and excluded profiles are
sorted the same way, so the first row is not always the rotator's next
pick. Sign-in lifetime preference applies after target eligibility; the
headroom order here ignores both sign-in lifetime and weekly renewal. An exhausted profile,
or one whose probe failed without usable replacement evidence, is not chosen.
A probe that failed or timed out means
the account's usage is unknown, not that it is used up: such a profile is not treated as
exhausted and is probed again on the next cycle.

## Preview a rotation

```bash
amplihack profile rotate --dry-run
```

```
cycle live=work work:s=88%,w=41% personal:s=20%,w=35% spare:s=0%,w=12%
would swap work->spare live s=88% w=41% target s=0% w=12% target-week-end=2026-10-20T08:00Z reason=threshold
```

A dry run probes every profile and prints what it would do. It takes no lock,
writes no rotate state, moves nothing and logs nothing. It never refreshes a
token or starts `claude`, so an expired login shows as unmeasured with its
cause, and the target can differ from a real run's. It also does not finish an
interrupted swap: if one is pending it prints
`would recover an interrupted swap (phase <phase>)` and leaves it for the next
real run. Run a dry run first, and again whenever you change a threshold.

### Check the target rules with stand-in readings

`tests/qa/claude-profile-rotate-room.sh` runs the candidate binary against
a temporary `HOME`, a fake `claude` and a loopback stand-in for the usage
service, with no real login and no `CLAUDE_CONFIG_DIR`. It needs `socat`. It
replays a case in which the live login filled while several others had room, and
checks thirteen cases: a dry run that reports the swap to the login below
`--session-at`; a one-shot cycle that moves `~/.claude` to it with
`reason=plan-room`; the usage service answering HTTP 429 with a last good
reading in the history, which gives a `reject:` line and no swap; HTTP 429
with no history, which gives one `no capacity known` ALERT and leaves
`~/.claude` unchanged; HTTP 429 with an identity read that fails, which moves
nothing; readings on which the live login still has room and nothing it may
move to qualifies, which says it would stay with the note; the stand-in's own
guards, where a bad, missing or oversized request is refused and serves no
fixture; a spend limit handed to the next cycle in a hand-off file, which
that cycle passes over once, with one `limit:` line, before the next cycle
moves to the login on its readings; the same case at
`--session-at 95 --week-at 98`, where every login below 95% of its session
is in the first tier and every week ends at the same time, so the rotator
moves to the one with the most room now
with no ALERT, records room for a waiting step, and stays without a note
while the live login is below both thresholds; a ledger that holds an
`overflow_blocked` map, where failing live probes and an old, roomy
reading in the history lead to no swap at 95/98 or at 85/90, and the saved
ledger drops that map; a session limit handed on by
`profile note-limit` and a week limit handed on in a file, each passed over
for one cycle; `overflow_blocked` and `platform_block` entries on a
login whose reading has room, which the cycle moves to and drops from the
ledger; and plan logins near their session limit, where the cycle moves onto
a marked credit login rather than to a login at 98%:

```bash
AMPLIHACK_QA_BINARY=target/debug/amplihack bash tests/qa/claude-profile-rotate-room.sh
```

The scenario file is `tests/qa/scenarios/claude-profile-rotate-room.yaml`. It
runs locally and is not part of CI.

## Rotate once

```bash
amplihack profile rotate
```

```
2026-10-18T12:40:05Z cycle live=work work:s=88%,w=41% personal:s=20%,w=35% spare:s=0%,w=12%
2026-10-18T12:40:05Z swap work->spare live s=88% w=41% target s=0% w=12% target-week-end=2026-10-20T08:00Z reason=threshold
```

The same lines go to the log. Afterwards `spare`'s login is in `~/.claude` and
`work`'s login is back in `~/.claude-profiles/work/`:

```bash
amplihack profile usage
```

```
PROFILE       WEEK             W-RESET      SESSION           S-RESET     STATE
spare (live)  █░░░░░░░░░  12%  10-20 09:00  ░░░░░░░░░░   0%   -           ok
personal      ███░░░░░░░  35%  10-22 02:00  ██░░░░░░░░  20%   10-18 15:00 ok
work          ████░░░░░░  41%  10-21 18:00  ████████░░  88%   10-18 13:00 ok
times: Europe/London
order: rotator pick (most room in the worse of session and week, then name)
```

A running `claude` picks up the new login when it next reads its credentials;
start new sessions to be sure.

The one-shot command runs whether the auto-switch toggle is on or off.

## Switch to a login by hand

To put a particular profile's login in `~/.claude` now, and keep it there:

```bash
amplihack profile switch spare
```

```
Live login moved: work -> spare
Default for new launches: spare
Rotation held on spare until `amplihack profile switch --none`.
```

`switch` makes the same swap the rotator makes, under the same lock, and
writes the same ledger entry, so `profile usage` and `rotate status` show
`spare` as live afterwards. The move works whether or not a rotator is
running (waking stopped sessions does not; see below), and it does not
measure usage, so it starts no `claude` process and works with no `claude` on
`PATH`. It does make the bounded identity reads needed to authorize the
swap. It moves the login even when `spare` has no capacity
left: you asked for `spare`, so the usage checks that stop a rotate swap do
not apply.

It also does three more things:

- **Sets the default.** `amplihack claude` with no `--profile` resolves to
  `spare`, which is the
  [live profile](#live-default-and-duplicate-logins), so it runs against
  `~/.claude`.
- **Holds rotation.** While the hold is in force, no rotate cycle swaps away
  from `spare` while it can serve. A login that cannot serve, because a limit
  on it was handed to the current cycle or its last stored reading shows its
  session or week at 100%, is the exception; see
  [What the hold changes](#what-the-hold-changes). A
  background rotator logs one line per cycle and measures nothing:

  ```
  2026-10-18T13:10:05Z skip: held by switch to spare; run `amplihack profile switch --none` to release
  ```

  `amplihack profile rotate` prints the same line and exits 0, and
  `rotate status` shows `hold: spare`.
- **Wakes sessions stopped by a usage limit.** A `switch` that moves a
  login writes a [swap record](#the-swap-record), as a rotator swap does,
  so the [limit-resume hook](#resume-sessions-stopped-by-a-usage-limit)
  resumes sessions that stopped before it. The switch reads
  no usage, so the record shows the login full only when the ledger holds
  it as full or its high-water peak is at 100%. A session it does not
  resume can be
  [continued in its own terminal](#continue-a-session-yourself).
  A waiting recipe step follows the
  [recipe-step switch rule](#steps-that-wait-on-a-usage-limit).

If no profile owned the login in `~/.claude`, `switch` first keeps it as
`default-original` (or the next free name), as the rotator does, and the
first line reads `Live login moved: default-original -> spare`.

If `spare` is already the live login, nothing moves; the first line is
`spare is already the live login; nothing moved.` and the default and the
hold are still set. Running `switch` with another name swaps again and moves
the hold to that profile.

### First login of a new host

A new host can have profiles that hold logins while `~/.claude` has none.
Name the profile whose login should go there first:

```bash
amplihack profile switch spare
```

```
Live login moved: spare into an empty ~/.claude
Default for new launches: spare
Rotation held on spare until `amplihack profile switch --none`.
```

The step is the same on every host whose profiles hold logins and whose home
folder has none. It uses only what is already on that host. No login is moved
between hosts, so a host with no signed-in profile gains nothing from it: sign
in to a profile there first, with `amplihack profile login <name>`.

`switch` holds rotation on the login you chose, as it always does. To let the
rotator choose again, run `amplihack profile switch --none`.

On a host with many stored logins and few
[recorded accounts](../reference/profile-command.md#recorded-account), the
switch takes longer, because it reads each login.

The login is moved, not copied. The next swap returns it to `spare`. All the
other checks of `switch` apply, so `~/.claude` must exist and be private to
you; if the folder is missing, make it with `mkdir -m 700 ~/.claude`. A
missing `~/.claude.json` is no obstacle.

`switch` fills `~/.claude` only when it never had a login that amplihack knows
of: nothing at all is at `~/.claude/.credentials.json`, the rotate ledger has
never named a live login, and no swap is half done. Otherwise it refuses and
says which condition does not hold; see
[When switch refuses](#when-switch-refuses). The rotator itself never fills an
empty `~/.claude`.

### Hand control back to the rotator

```bash
amplihack profile switch --none
```

```
Default profile cleared.
Rotation released; the rotator picks the best login on its next cycle.
```

This moves no login. `spare` stays in `~/.claude` until a cycle decides to
swap, by the usual [rules](#when-a-swap-happens). Run
`amplihack profile rotate` to have that cycle now.

If a different build runs the rotator, the switch still saves the incoming
login's identity. When `spare` has no recorded account and the usual
[ownership checks](../reference/profile-command.md#seeding-a-record) pass,
the cycle logs `seeded: recorded account for live profile spare` and can
swap in that same cycle. If the identity is still missing,
[check and record the account](#record-a-profile-that-shows-no-record).

### What the hold changes

- **Limit-stopped sessions wait.** The held cycles swap nothing, so they
  write no swap record and the limit-resume hook resumes nothing while the
  hold is in force. After `switch --none`, the next qualifying swap can
  wake them. For manual recovery, follow
  [Continue a session yourself](#continue-a-session-yourself).
- **The hold beats every rule that picks a target.** The cycle checks the
  hold before it measures or chooses a profile. The hold is its own file, so
  `.default` can stay unset for features that ask for that; `switch --none`
  clears both.
- **The hold gives way to a login that cannot serve.** When an agent step,
  the stop hook or `profile note-limit` hands on a limit the held login met,
  such as its organisation's monthly spend limit, its credit limit, or a
  session or weekly limit, the cycle that reads it does not follow the hold.
  The same applies while the login's last stored reading
  shows its session or week at 100%, until that window's stated reset: for
  example a login you used by hand that filled its window. Such a cycle
  measures and can move to a login with room, after one line such as:

  ```
  2026-12-18T13:12:05Z skip: pin on spare not followed: spare has no room (session limit until 2026-12-18T13:52Z)
  ```

  A limit handed to the cycle ends the line with `(spend limit this cycle)`
  or the kind it met instead. For a stored reading at 100%, `rotate status`
  shows `hold: spare (not followed while it has no room: session limit
  until 2026-12-18T13:52Z)`. The hold itself stays: once the login can serve
  again it holds again, on whichever login is then live, and does not move
  back to `spare`. `rotate status` then shows `hold: spare (holding live
  login work, not spare)`. That login is not measured while held, so a limit
  handed on for it, or a stored reading at 100%, releases the hold in the
  same way, with the line `skip: pin on spare not followed: work has no room
  (<limit> until <time>)`, and the cycle can move again, including back to
  `spare`. Run `switch spare` again to return to it, or `switch --none` to
  clear the hold.
- **The hold beats usage credits too.** A `switch` onto an
  [overflow profile](#use-usage-credits-when-every-plan-login-is-exhausted)
  keeps you on credits, spending, even while a plan login has capacity. A
  `switch` onto a plan login never moves onto credits, even when every plan
  login runs out. Run `switch --none` to let the rotator decide again. See
  [Pin and overflow](../reference/profile-command.md#pin-and-overflow).
- **A rotator that does not know the hold does not see it.** If the running
  rotator has not recorded at start-up that it honours the hold, `switch`
  still moves the login and exits 0, but prints a warning:

  ```
  amplihack: the Claude login rotator (pid 48211) has not recorded that it honours the switch hold and may swap away; restart it: amplihack profile rotate stop && amplihack profile rotate start
  ```

  Run those two commands, or that rotator may swap away on its next cycle.
  A rotator that recorded the hold prints no warning, even when it runs
  from another amplihack binary after an install.

### When switch refuses

`switch` checks everything before it moves anything, and it refuses to move
the login of every profile the rotator would not swap to: the reasons in
[Rotate candidates](../reference/profile-command.md#rotate-candidates). A
refused `switch` changes nothing. The default for new launches, the hold,
the rotate ledger and the live login all stay as they were, and the command
exits with status 1 and the reason on stderr:

```
error: swap refused: profile spare is not a rotate candidate (excluded): it is in the auto-switch exclude list; remove it with `amplihack profile auto-switch exclude --remove spare`, or from the shared exclude file when it is listed there, first
hint: nothing was moved; see "Swap refused" in docs/howto/claude-profile-rotation.md
```

`switch` writes `.default` only after the switch has succeeded, together
with the hold and under the same lock. A hold and a default from an earlier
`switch` stay where they were, so plain `claude`, recipe steps and amplihack
launches that read the default pointer keep using the current live login.
See [profile selection](claude-profiles.md#choose-a-profile).

Before those checks it runs [recovery](#recovery), as every rotate cycle
does. If an earlier swap was interrupted, recovery finishes or rolls it back
and logs a `recovery: ...` line, and that stays done even when `switch`
then refuses. Without a pending recovery, a refusal changes nothing.

| Message | What to do |
|---------|------------|
| `state lock busy` | A rotate cycle or an auto-switch swap is running. Try again in a moment. |
| `rotate recovery is inconsistent: ...`, `auto-switch recovery is inconsistent` | See [Recovery](#recovery). |
| `no login in ~/.claude; no swap: the rotate ledger names a login that was live` | `~/.claude` had a login and it has gone, so `switch` does not fill the folder. Log in with plain `claude` first. |
| `no login in ~/.claude; no swap: something that is not a usable login is there` | `~/.claude/.credentials.json` is a link, a folder, a damaged or unreadable file, a file without a subscription login, or a login whose account could not be read while the ledger names no live login (its sign-in has ended, or the network is down). `switch` never replaces it. If the network was down, run `switch` again when it is back. Otherwise look at the file, then log in with plain `claude`. |
| `no login in ~/.claude; no swap: its login path cannot be read` | Check the owner and mode of `~/.claude`. |
| `a login appeared in ~/.claude; it stays and nothing was moved` | Someone logged in while `switch` was filling an empty `~/.claude`. Run `switch` again to swap that login out. |
| `the account in ~/.claude is not the one the ledger names (live=work); no swap` | Someone ran `/login` in `~/.claude`; follow the steps in [Swap refused](#swap-refused). |
| ``profile spare has no stored login; run `amplihack profile login spare` first`` | The profile has no `.credentials.json` of its own. Log it in, then switch. Not checked when `spare` is already live. |
| `profile spare is not a rotate candidate (link not possible): ...` | Only on a host that cannot make the [credit link](../reference/profile-command.md#the-credit-link) (`~/.claude` and the profile root on different file systems, or no atomic exchange): a running session uses `spare` (`CLAUDE_CONFIG_DIR` set to its directory), and moving its login without a link would log that session out. End it, then switch. Where the link can be made, a running session refuses nothing: `switch` moves the login into `~/.claude` and leaves a link to it in `spare`'s folder, so the session keeps reading the same file. On a host without the link, a credit login (marked `overflow=`) with a running session is not refused: `switch` moves nothing, sets no pin, writes the default pointer so launches that read it use that profile's folder directly, and exits 0. It is still refused, with the `(leased)`, `(hosting)` or `(parked)` reason, when auto-switch also holds that login. A pin from an earlier switch stays in place, and `switch` prints a second line naming it. If the message says running sessions cannot be seen, `/proc` cannot be scanned here and no link can be made either, so `switch` refuses every profile but the live one and credit logins, changes nothing and exits 1. |
| `profile spare is not a rotate candidate (leased): ...`, `(hosting)`, `(parked)` | Auto-switch has lent `spare`'s login to another session, or `spare`'s directory holds another account's login. Wait for that session to end; auto-switch then returns the logins. |
| `profile spare is not a rotate candidate (excluded): ...` | `spare` is in the auto-switch exclude list, which keeps it out of rotation; a switch is a rotation done by hand. Remove it with `amplihack profile auto-switch exclude --remove spare`, then switch. If `spare` is listed in the shared exclude file, remove it there instead; this command never changes that file. |
| `profile spare is not a rotate candidate (no account): ...` | The login has no usable trusted account evidence. Resolve the identity-read failure; editing `oauthAccount` cannot authorize the switch. |
| `profile spare is not a rotate candidate (needs sign-in): ...` | `spare`'s login cannot be renewed: the token server rejected its refresh, or its access token expired and it has no refresh token, or it has no access token. Log it in again with `amplihack profile login spare`. The rotator does not count it as unknown, and it does not hold a move onto overflow. |
| `profile spare is not a rotate candidate (directory refused): ...` | The `spare` directory is a symlink, not yours, or open to group or other users. Run `chmod 700` on it, or recreate it if it is not yours. While it is refused, the rotator does not move onto overflow profiles; see [When a plan login cannot be measured](#when-a-plan-login-cannot-be-measured). |
| `profile spare is not a rotate candidate (no login): ...` | `spare`'s `.credentials.json` is a symlink, not yours, readable by others or hard-linked. See [Swap refused](#swap-refused). |
| Any reason in the [Swap refused](#swap-refused) table | As described there. |

If the swap ran but the hold or the default could not be written, `switch`
says so and exits with status 1:

```
error: the live login moved to spare, but writing the default pointer failed: Permission denied (os error 13); run `amplihack profile switch spare` again
```

The login did move. Fix the cause and run the same `switch` again: it finds
`spare` already live and writes what was missing.

## Run rotation in the background

Background rotation runs unless auto-switch has been turned off. To be sure
it runs, turn it on:

```bash
amplihack profile auto-switch on
amplihack profile rotate start
```

```
rotate: started (pid 48213), checking every 600s
log: /home/you/.claude-profiles/.auto-switch.d/rotate/rotate.log
root: /home/you/.claude-profiles
```

Turning the toggle on also enables auto-switch for profiled sessions; see
[Switch accounts automatically](claude-profiles.md#switch-accounts-automatically).
If auto-switch has been turned off (`auto-switch off`, or
`AMPLIHACK_CLAUDE_AUTO_SWITCH=0` in the environment `start` ran in), `start`
prints a warning and starts anyway; the background process then writes
`idle: auto-switch is off` and does nothing until it is turned on. With no
auto-switch setting at all, rotation runs. It re-reads the toggle on every cycle, so
`auto-switch off` and `auto-switch on` take effect without a restart.

Check on it:

```bash
amplihack profile rotate status
```

```
root: /home/you/.claude-profiles (source: config)
rotate: running
autostart: on (default)
owner: none
pid: 48213
live: spare
last cycle: 2026-10-18T12:50:05Z stayed
capacity: headroom 2.07 login-weeks of 4 (52%), usable 2 of 4 logins, runway ~9 h (as of 2026-10-18T12:50:05Z, 3m ago, rotate cycle)
log: /home/you/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

The `capacity:` line is read from the usage history the rotator keeps; see
[See how much capacity is left](#see-how-much-capacity-is-left).

Stop it:

```bash
amplihack profile rotate stop
```

```
rotate: stopped (pid 48213)
```

`stop` signals the process only after checking it is this user's
`amplihack profile rotate watch`. A cycle that is moving a login finishes
before the process exits. A cycle that is still measuring is abandoned: the
probes are stopped and nothing is moved. If the pid file names a process that has gone, or
some other program, `status` reports `stale`, and `stop` removes the pid file
without signalling anything.

The background process keeps running after you log out. It does not survive
a reboot, but with auto-switch on the next `amplihack claude`,
`amplihack launch` or `amplihack profile run` starts it again; see
[Start the rotator automatically](#start-the-rotator-automatically).

To run the loop in the foreground instead, for example under your own
supervisor, use `amplihack profile rotate watch`. It takes the same flags as
`start` and stops on Ctrl-C.

## Start the rotator automatically

When auto-switch is on, every amplihack launch of Claude checks whether the
rotator is running and starts it if it is not. You do not need to run
`rotate start` after a reboot.

```bash
amplihack profile auto-switch on
amplihack claude
```

```
amplihack: started Claude login rotator (pid 48213); 'amplihack profile rotate autostart off' to disable
```

That line goes to stderr, and only from the launch that started the rotator.
A launch that finds it already running prints nothing. Claude then starts as
usual; the check never waits, never changes the launch's exit status and
never writes to stdout.

### What starts it

These commands check, before they start Claude:

- `amplihack claude`
- `amplihack launch`
- `amplihack profile run <name> -- ...`

The Claude Code `SessionStart` hook does not start the rotator, and neither
does any other `profile` command.

A launch with `--profile <name>` also starts it. The rotator always manages
`~/.claude`, whichever profile the launch itself uses.

### When it does not start

A launch starts the rotator only when all of these hold:

- Auto-switch is **on**: you have run `amplihack profile auto-switch on`, or
  `AMPLIHACK_CLAUDE_AUTO_SWITCH=1` is set. With no auto-switch setting at all,
  nothing starts automatically, even though a rotator you start by hand still
  rotates.
- Autostart is on (it is by default; see
  [Turn autostart off](#turn-autostart-off)).
- The profile root exists, is not a symlink, is owned by you and is not
  writable by other users.
- You are not running as root.
- The launch is not under Docker: no `--docker`, and Docker not turned on
  through the environment. The environment turns it on only when
  `AMPLIHACK_USE_DOCKER` has a true value, the launch is not already inside a
  container, and Docker is running; `AMPLIHACK_USE_DOCKER=0` does not stop the
  rotator starting. `--auto` launches do start it.
- amplihack can tell whether a rotator is already running, which needs
  `/proc`. Without it nothing starts.
- No rotator is running for that root.
- `rotate start` would not refuse: the
  [tmux prototype](#move-from-the-tmux-prototype) is not holding its lock.
- The launch is not a step of a recipe run: `AMPLIHACK_RECIPE_RUN_ID` is
  unset or empty. `amplihack recipe run` sets it for every step.
- No service manager owns rotation: there is no
  [owner marker](#run-the-rotator-under-a-service-manager).

When auto-switch is off, a launch does nothing extra: it creates no file,
takes no lock and prints nothing.

### Many launches at once

Recipe runs and `multitask` start many Claude sessions in parallel. Launches
inside a recipe run never start the rotator: they see
`AMPLIHACK_RECIPE_RUN_ID` and stop before reading anything. Start the rotator
before the run, or let the `amplihack claude` you start the run from start it.

Other launches check as usual, and only one rotator ever runs: a launch that
finds the rotator running stops there, and otherwise it tries the state lock
without waiting. If another launch holds
the lock, it gives up silently. The launch that gets the lock checks again
before it starts the rotator and writes the pid file while it still holds the
lock.

### What the started rotator uses

An automatically started rotator is the same background process `rotate
start` runs, with the same pid file, log and
[root record](#which-root-the-rotator-uses). The differences:

- It uses the profile root the launch resolved.
- It keeps the `AMPLIHACK_ROTATE_*` [thresholds](#change-the-thresholds) and
  the `AMPLIHACK_PROFILE_USAGE_*` [probe settings](#when-the-host-is-heavily-loaded)
  set in the environment of the launch that started it, and that launch's
  `amplihack` binary. To change them, run `rotate stop`, then
  `rotate start` with the settings you want.
- It does not run [recovery](#recovery) before it starts; its first cycle
  does that under the lock.

If a `AMPLIHACK_ROTATE_*` value in the launch's environment is invalid, the
rotator is not started. The launch carries on, and the reason is written to
`<root>/.auto-switch.d/rotate/rotate.err`, as is every other failure to
start. Each start adds a line naming the pid and binary:

```
2026-10-20T08:02:11Z autostart: started pid 48213 exe /home/you/.cargo/bin/amplihack
```

A rotator started from a development build (`target/debug/amplihack`) keeps
running that binary after you remove the worktree it came from. Check the
`exe` in `rotate.err` and restart it from your installed binary if needed.

### Turn autostart off

```bash
amplihack profile rotate autostart off
```

```
autostart: off (setting)
```

This stops launches from starting the rotator. It does not stop one that is
already running. To stop rotation for good, turn autostart off first, then
stop the rotator, so that no launch in between starts it again:

```bash
amplihack profile rotate autostart off
amplihack profile rotate stop
```

Turn it back on with `amplihack profile rotate autostart on`. With no
argument, the command prints the current state:

```bash
amplihack profile rotate autostart
```

```
autostart: on (default)
```

To turn it off for one shell or one CI job, which overrides the setting:

```bash
export AMPLIHACK_ROTATE_AUTOSTART=0     # or off
export AMPLIHACK_ROTATE_AUTOSTART=1     # or on
```

`rotate status` and `auto-switch status` both show the state:

```
rotate: running
autostart: on (default)
```

```
switch: off (file)
autostart: on (default) — inactive (auto-switch off)
```

The source in brackets is `default` (no setting), `setting` (from
`rotate autostart on|off`), `env` (from `AMPLIHACK_ROTATE_AUTOSTART`) or
`corrupt` (the setting file cannot be trusted; autostart counts as off until
you run `rotate autostart on` or `off` again).

## Run the rotator under a service manager

To have a service manager such as systemd keep the rotator running, run
`rotate watch` in the foreground with `--supervised`. In a systemd user unit:

```ini
ExecStart=/home/you/.cargo/bin/amplihack profile rotate watch --supervised=amplihack-rotator.service --interval 120 --session-at 70
```

Stop any rotator that is already running before you enable the unit. A
supervised `watch` refuses to run beside another rotator, exits with status 1
and writes no owner marker, so the unit would restart and fail until that
rotator stops:

```bash
amplihack profile rotate stop
systemctl --user enable --now amplihack-rotator.service
```

If `systemctl --user status amplihack-rotator.service` shows the unit
failing because a rotator is running, a launch started one between the two
commands. Run `amplihack profile rotate stop` again; the unit's next restart
then succeeds.

A supervised `watch` writes an owner marker,
`<root>/.auto-switch.d/rotate/owner`, naming the unit and its pid. While the
marker exists, launches never start a rotator of their own, even when
autostart is on, so the unit's rotator is the only one. The marker stops
autostart only: `amplihack profile rotate start` does not read it, so do not
run `rotate start` while the unit is enabled. A `watch` that systemd runs
as a service, where `INVOCATION_ID` is set and the last component of its
`/proc/self/cgroup` path is a `.service` unit other than `user@<uid>.service`,
records itself even without the flag; the flag lets you name the unit.
Without a name, the unit is read from `/proc/self/cgroup`, and failing that
`amplihack-rotator.service` is used.

`rotate status` shows the owner straight after the autostart line (excerpt):

```
rotate: running
autostart: on (default) (deferring to amplihack-rotator.service)
owner: amplihack-rotator.service pid 48213 (running); autostart defers to it
pid: 48213
```

Show the owner on its own with:

```bash
amplihack profile rotate owner
```

```
owner: amplihack-rotator.service pid 48213 (running); autostart defers to it
```

### When the owner stops

The marker stays when the unit stops, so that launches do not start a rotator
while the service manager is restarting it. When the unit restarts, the new
`watch` writes its own pid. Until then, each launch prints one line to stderr
and still starts Claude:

```
amplihack: rotation is owned by amplihack-rotator.service, which is not running; run 'amplihack profile rotate owner clear' to let launches start the rotator
```

With autostart off, the line ends after `which is not running`, since
clearing the marker would not start a rotator. `status` shows:

```
owner: amplihack-rotator.service pid 48213 (not running); autostart defers to it; run 'amplihack profile rotate owner clear' to release
```

If the marker is damaged, or is not a private file owned by you, launches
still defer, and the line says the marker is unreadable. `status` then shows:

```
autostart: on (default) (deferring to an unreadable owner marker)
owner: unreadable; autostart defers to it; run 'amplihack profile rotate owner clear' to release
```

If the profile root itself is not private, launches never start a rotator,
and `status` does not read the marker:

```
autostart: on (default) (skipped: root is not private)
owner: not read (root is not private)
```

### Hand rotation back to launches

When you retire the unit, stop and disable it, then clear the owner:

```bash
systemctl --user disable --now amplihack-rotator.service
amplihack profile rotate owner clear
```

```
owner: cleared (was amplihack-rotator.service)
```

The next launch starts the rotator as described in
[Start the rotator automatically](#start-the-rotator-automatically).
`owner clear` is the only command that removes the marker: `rotate stop`,
`rotate start` and a `watch` without `--supervised` leave it alone. A `watch`
without `--supervised` that finds a marker prints a note to stderr and runs
anyway.

### A watch that claims ownership by mistake

systemd sets `INVOCATION_ID` for every process in a unit, including a shell
inside one. A shell started from a tmux or terminal server that the user
manager runs inherits it too, but such a shell runs in a `.scope`, so a
`rotate watch` started from it does not claim ownership. A `rotate watch` you
start by hand from a shell inside a `.service` unit does record itself as
the owner. Stop it, then run `amplihack profile rotate owner clear`.
Rotators started by `rotate start` or by a launch never claim ownership,
because `INVOCATION_ID` is removed from their environment.

An `amplihack` binary that does not know the marker ignores it. Upgrade
every binary that launches Claude against the root.

## See who turned rotation off

Each change to the autostart setting or to the auto-switch toggle adds a
`change:` line to the rotate log, naming the process that made it, its
parent's command line and, for a recipe step or a systemd unit, the run or
invocation id:

```bash
grep ' change: ' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

```
2026-11-01T09:14:02Z change: auto-switch on -> off by pid=51877 ppid=51702 parent="bash /home/you/bin/pause-rotation.sh" recipe_run=3f9c2a1e-6b7d-4c1e-9a52-0d8e7b6f4a21
2026-11-01T09:20:45Z change: rotate-autostart on -> off by pid=52011 ppid=4120 parent="-bash"
```

Only real changes are logged: running `off` when the setting is already off
adds nothing. Threshold and exclusion changes, and the
`AMPLIHACK_ROTATE_AUTOSTART` and `AMPLIHACK_CLAUDE_AUTO_SWITCH` variables,
are not logged. Secrets in the parent command line are replaced by `***`
before the line is written: `NAME=value` pairs, the values of flags such as
`--api-key`, `--token` or `--pass`, headers such as `Authorization: ...`,
`curl -u user:password`, `mysql -p<password>`, passwords in URLs and URL
parameters such as `access_token=`. Like the rest of the log,
the file is private to you (`0600`).

While auto-switch is off, the rotator idles. If the live login is exhausted
at the same time, it writes an ALERT on every cycle, and `rotate status`
shows it as an `alert:` line:

```
2026-11-01T10:10:05Z ALERT: auto-switch is off while the live login is exhausted (spare: 100% used, threshold 90%)
```

```
alert: auto-switch is off while the live login is exhausted (spare: 100% used, threshold 90%)
```

The percentage is rounded down. A login stopped by a usage limit shows
`(spare: usage limit reached, resets 2026-11-01T14:00:00Z)` instead, with
the reset time in UTC. If a ledger or `usage.json` cannot be read, the
check cannot run: the log shows `skip: alert check failed: <error>` and
`status` shows `alert: unavailable (<error>)`.

The ALERT changes nothing by itself. Turn auto-switch back on with
`amplihack profile auto-switch on`, or move the login by hand with
[`profile switch`](#switch-to-a-login-by-hand). The `change:` lines show what
turned it off.

## Which root the rotator uses

The rotator keeps the profile root it was started with. `start` passes that
root to the background process in `AMPLIHACK_CLAUDE_PROFILE_ROOT`, so the
process does not depend on the shell that started it. Closing that shell,
unsetting the variable or changing the saved root with `amplihack profile
root` does not move a running rotator.

`start` also records the root in `~/.amplihack/rotate-root`. When `status` or
`stop` runs in a shell whose root now resolves elsewhere, for example a cron
job with no saved root, they find the running rotator through that record and
say so on the first line:

```bash
env -i HOME="$HOME" PATH="$PATH" amplihack profile rotate status
```

```
root: /home/you/.claude-profiles (pinned by running rotator)
rotate: running
autostart: on (default)
owner: none
pid: 48213
live: spare
last cycle: 2026-10-18T12:50:05Z stayed
log: /home/you/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

To move the rotator to a new root, stop it and start it again from a shell
that resolves the new root:

```bash
amplihack profile rotate stop
amplihack profile root /home/you/new-profiles
amplihack profile rotate start
```

Only one rotator is tracked: the record names the most recent `start`. See
[Rotate root record](../reference/profile-command.md#rotate-root-record) for
the exact rules.

## Change the thresholds

| Flag | Variable | Default | Meaning |
|------|----------|---------|---------|
| `--session-at N` | `AMPLIHACK_ROTATE_SESSION_AT` | `85` | Swap when the live session use reaches N%. |
| `--week-at N` | `AMPLIHACK_ROTATE_WEEK_AT` | `90` | Swap when the live weekly use reaches N%. |
| `--target-week-max N` | `AMPLIHACK_ROTATE_TARGET_WEEK_MAX` | `95` | The ceiling includes N%. The named fallback skips a move at N% that it would immediately reverse. Above N%, the rotator uses [remaining plan room](../reference/profile-command.md#weekly-room-above-the-ceiling) before credits, with the named fallback last. This ceiling is separate from `--week-at`. |
| `--margin N` | `AMPLIHACK_ROTATE_MARGIN` | `5` | While the live login still has room, a swap needs a target with at least N more points of room (never less than 1). |
| `--upgrade-margin N` | `AMPLIHACK_ROTATE_UPGRADE_MARGIN` | `30` | Swap without reaching a threshold when a target has at least N more points of headroom. |
| `--hold SECS` | `AMPLIHACK_ROTATE_HOLD` | `3600` | No upgrade swap, and no swap onto a login at or above `--session-at` while the live login has room, for this long after the last swap, a rotator swap or a `profile switch`. `0` turns the hold off. |
| `--overflow-wait SECS` | `AMPLIHACK_ROTATE_OVERFLOW_WAIT` | `1800` | Use an [overflow profile](#use-usage-credits-when-every-plan-login-is-exhausted) only when the next plan reset is further away than this. |
| `--sign-in-end-margin DURATION` | `AMPLIHACK_ROTATE_SIGN_IN_END_MARGIN` | `2h` | Leave a login out of the choice of target from this long before its sign-in ends, and move off the live login then. A whole number with `s`, `m`, `h` or `d`; a bare number is seconds. `0` turns it off. See [Before a sign-in ends](#before-a-sign-in-ends). |
| `--sign-in-end-alert-days N` | `AMPLIHACK_ROTATE_SIGN_IN_END_ALERT_DAYS` | `3` | Write an ALERT when a login's sign-in end comes within N days. `0` turns this ALERT off. |
| `--models MODEL[,MODEL]` | `AMPLIHACK_ROTATE_MODELS` | none | List every model the sessions use (`Fable`, `Opus`, `Sonnet`). Only those model weeks and the all-models week count. The live login's week for them is read whenever it could matter, so the move comes before that week is spent, and the next login is chosen on its room for them. Before a move onto a login whose reading has no week for one, the rotator makes one call naming it; a record of a limit on a model not named does not keep a login out. |
| `--credit-fallback PROFILE` | `AMPLIHACK_ROTATE_CREDIT_FALLBACK` | none | The profile the host takes, even with its usage reading full, when no plan login has room. It ranks normally below `--target-week-max` and last above it. At the ceiling it remains eligible unless it would immediately yield back to the current login. Once live on plan room at or above the ceiling, it yields to another plan login with room. On credits, the host leaves it as soon as another plan login has room. When the fallback's own live read fails, HTTP 429 included, it leaves on the third failed read in a row; after a 429 it takes a target that a read of this cycle shows with room, and moves unconfirmed on a last good reading only when none is confirmed. See [Rotate credit fallback](../reference/profile-command.md#rotate-credit-fallback). |
| `--interval SECS` | `AMPLIHACK_ROTATE_INTERVAL` | `600` | Longest wait between cycles, for `start` and `watch` only. A limit record or a recorded reset runs a cycle sooner; see [Rotate wake](../reference/profile-command.md#rotate-wake). |

A flag beats the variable, and the variable beats the default. For example, to
rotate earlier and check every five minutes:

```bash
amplihack profile rotate start --session-at 75 --interval 300
```

Flags for `start` and `watch` go after the subcommand.
`amplihack profile rotate --session-at 75 start` is a usage error.

`start` fixes the settings when it starts. Changing a variable later has no
effect on a running background process; run `stop` and then `start`.

## When a swap happens

Each profile's *room* is `100 - max(session %, week %)`, rounded down. A
profile with no session window yet counts as 0% session use. A profile that is
`session_exhausted` or `weekly_exhausted`, or at 100% on either window, has
no room.

By default the weekly figure is the largest of the all-models week and
every available model week. To count only the all-models, Opus and Sonnet
weeks for the live login and every target, try:

```sh
amplihack profile rotate --dry-run --models Opus,Sonnet
```

**Include every model your sessions use.** In this example a session that
uses Fable can land on a login whose Fable week is spent. Leave the list
unset to protect every model. The list affects rotation decisions only.
`profile usage` and the status line still show all observed weeks.

Request and text probes record each model's percentage, reset
and observation time in the account's stored usage. Status-line updates also
record model weeks when supplied. A later reading that omits a model keeps
its previous observation until its reset, without changing its age. At the
reset time the observation expires. A model percentage without a usable reset
can affect the direct decision but is not retained for passive use.

The usage endpoint gives no model's week. When `--models` names the models
this host's sessions use, the rotator also runs the `/usage` text for the
live login, to read their weeks. It does so only in a cycle in which the
answer could matter: when the all-models week has risen by 5 points since
the last run, when it has fallen or started again, or when the model's week
can have reached `--week-at`, or 100% for a login that stays live above
`--week-at`, counted at two points for each point of the all-models week. In
the other cycles the stored model week stands, and the cycle line gives its
age as `model-cached=<n>s`. The room used to rank a target
is what is left of the fullest of its
session, its all-models week and the week of each named model. A login with no
figure for the model ranks beside those with one, on its session and
all-models week, and is read for the model before it is taken. The choice is
then made again on that figure. When the read fails or shows no named model,
the login ranks after those with a figure and room, for that cycle. A login
whose week for the model is spent ranks last.
When no login has room for the model, `rotate status` prints
`model room: no login has room for <model>`. See
[The week of the model in use](../reference/profile-command.md#the-week-of-the-model-in-use).

The rotator moves `~/.claude` only to a login that has room now. A login is a
*target* only if all of these hold:

- the rotator has a reading it can use: one taken in this cycle or, when a
  probe was rate-limited or failed in transport, the login's last good reading
  from the last 5 hours (see
  [When probes fail](#when-probes-fail));
- both windows are below 100%;
- its weekly use is at or below `--target-week-max` (95% unless you change
  it), except for [weekly room above the ceiling](../reference/profile-command.md#weekly-room-above-the-ceiling) as a last resort before credits;
- no limit on it was handed to the current cycle: a spend limit, a credit
  limit, a session limit or a weekly limit that an agent step, the stop hook
  or `profile note-limit` reported. The next cycle judges it on its readings
  again;
- its token has not expired.

If you set `--credit-fallback`, the named profile competes normally for
plan work below the ceiling. At the ceiling it remains eligible unless it
would move straight back to the current login on the same readings.
Above it, the rotator takes that profile only when no other plan login
can take the work. A live fallback
can start spending credits between readings when its week fills. So once
its week reaches the ceiling, the rotator moves to another plan login
with room, even if the target has less headroom. It tries targets at or
below the ceiling first, then those above it. The session margin still
applies. With no such target, it stays. The move off the fallback is
[confirmed](../reference/profile-command.md#rotate-confirmation) like any
other, so while the live session is below `--session-at`, a first target that
has filled up can put it off to a later cycle.

Otherwise the rotator compares the live account with the targets as follows.

1. **The live login has no room.** A limit event this cycle, a session or
   all-models week at 100%, a full week for a model named by `--models`,
   or evidence of no room after a failed read can leave a live plan login
   with no room. The target needs no `--margin` advantage in room over
   that login. Its session must still be below `--session-at` by at least
   `--margin`.

   A one-shot `rotate` takes the best target. When a limit event, a full
   session or all-models week, or evidence after a failed read shows the
   live login cannot run, `watch` takes the first qualifying plan login
   it confirms in target order. A full week for one model alone does not
   end the walk early. A working credit login or the named credit fallback
   can still run with a full plan window.

   The reason is `threshold`, or `plan-room` when the target's
   week is at or above `--week-at`. When this cycle received a limit event for the
   outgoing login, the swap line shows `reason=limit-event` and ends with the
   kind of limit. Otherwise the usual swap reason applies. An unconfirmed move
   includes the confirmation failure and reading age before any limit clause. With no
   such target, it stays, or the overflow rules move it to a credit login.
2. **The live login has room but has reached a threshold.** The session is at
   or above `--session-at`, or the weekly use is at or above `--week-at`. It
   swaps only to a target with at least `--margin` more room than the live
   login has (and at least 1 more). In `watch`, a session projection that
   reaches the threshold next cycle also triggers this decision now, with
   `reason=projected`. For either reason the target must also have session
   room: its session below `--session-at` by at least `--margin`. When the
   live login's session (or its projection) made the swap due, the target's
   session must also be below the live login's, whatever either login's
   week; a swap the week alone makes due is exempt from that part. With
   none, the rotator stays and writes one `stay:` line with the next session
   reset. In `watch`, such a swap reads every plan login before it chooses.
   A live account that could not be measured counts as
   room 0, but is swapped only as described in
   [When the live login cannot be measured](#when-the-live-login-cannot-be-measured),
   and only to a target with session room.
3. **No target.** If no login has room, it writes one `ALERT` line and leaves
   `~/.claude` alone. If a login has room but none has enough more than the
   live login, it writes one `stay:` line instead, because the live login
   can still run work. See [When no account has capacity](#when-no-account-has-capacity).
4. **Upgrade.** If no threshold is reached, it swaps to the first-ranked target
   with at least `--upgrade-margin` more room, unless the last swap was less than
   `--hold` seconds ago. An upgrade never moves to a login in another
   organisation.

Target eligibility comes first: capacity, organisation, exclusions, running
sessions, leases, limits handed to the current cycle and billing rules
still apply. Among
qualifying plan targets, a known future sign-in end is preferred to an
unknown end. Later known ends rank ahead of earlier ones, but only up to
`--sign-in-end-alert-days`: every known end beyond the alert days ranks the
same, so the target ranking decides between those logins. With
`--sign-in-end-alert-days 0` there is no such cap: a later known end ranks
first at any distance. An
unknown end alone does not exclude a login. A login whose reported end has
passed is never a target, even when its usage probe still answers or the
sign-in-end margin is disabled. Explicit profile switching also refuses it.

When sign-in lifetime, shared use and model class tie, compare these in order.

1. Prefer session use below `--session-at`.
2. On a due swap, prefer a session that stays below `--session-at` over
   the watch’s look-ahead at the live login’s measured rate. For example,
   with a threshold of 95% and a projected rise of 12 points, a session
   at 0% comes before one at 83%, even if its week renews later. When
   neither lasts or the rate is unknown, keep the usual renewal order.
3. Among logins with session and model room, prefer the earliest future
   all-models week end. Ends that round to the same hour tie. For example,
   09:59:30 and 10:00 UTC count as the same renewal. Missing or elapsed
   ends come last. The rotator checks whether an end has passed before rounding.
4. Prefer the most room, including the weeks of the models `--models` names.
5. Prefer the lowest weekly use, then use the remaining [tie breaks](../reference/profile-command.md#ranking).

When both sessions last, a qualifying login at 60% whose week renews in ten hours
comes before one at 10% whose week renews in five days. To check the renewal order,
run `amplihack profile rotate --dry-run`. A one-shot preview lacks the watch’s
session rate, so its choice can differ. The swap line shows
`target-week-end=` in UTC when the reading reports an all-models end,
even if a model week determined the percentage. An earlier renewal alone
never triggers a move. The same hold and upgrade margin still apply.

Watch traversal, one-shot selection, confirmation and locked reconsideration
use this preference. A longer-lived login that fails an existing target
rule cannot displace an eligible one.

For example, with `--session-at 85`, `--week-at 90` and `--margin 3`, the live
`work` reaches 100% of its session. `login-al` reads `s=0%,w=95%` (room 5),
`login-ar` `s=88%,w=20%` (room 12) and `login-aj` `s=90%,w=10%` (room 10).
`login-al` is the only one below `--session-at`. With equal lifetime
preference it ranks first, and the swap is made at once with `reason=plan-room`, because its week is past
`--week-at`. Before the swap, `work` at `s=86%,w=65%` had room 14, so it
stayed: `login-al` did not have `14 + 3`.

The hold stops flapping. Just after a swap, the account that was swapped out
often has its session window reset and looks fresh; without the hold the next
cycle would swap straight back. Two kinds of move are held for `--hold`
seconds after the last swap: an upgrade, and a swap off a login that
still has room onto a login at or above `--session-at`. In the example,
`login-al` now has room 5, and `login-ar` has room 12, which would qualify, but
`login-ar` is at 88% of its session, so the rotator stays on `login-al` and
writes a `stay:` line until the hold ends. A swap off a login that has no
room is never held, and nor is a swap to a login below `--session-at`.

Before a swap based on usage, the rotator confirms the chosen target with
the configured probe method. A successful read made during the watch's
candidate walk can confirm the target. Passive readings cannot. A counted model
week at or above `--week-at` rejects the target, including equality. The
session limits and all-models weekly ceiling still apply.

If the target no longer qualifies, the rotator decides again using the new
figures. When the target's read failed, HTTP 429 included, the next candidate
is read in the same cycle, until one is confirmed or none is left. If a
confirmation shows no room, the rotator also tries the next candidate when
the live session has reached `--session-at` or the live login cannot run.
Below that threshold a weekly trigger alone allows just one answer.
Each target gets at most one confirming read (a one-shot run may also have read
it to rank it), and a failed, unusable or older read confirms none. The one
move onto an unconfirmed target is off a live login that cannot run; see [When
probes fail](#when-probes-fail). A login with a limit handed to the cycle is
never a target in that cycle. See the [confirmation
reference](../reference/profile-command.md#rotate-confirmation).

If the `claude` fallback shows older usage for a login just left, the
cycle line shows the usable held figures with their age (`cached=<n>s`).
A `reject:` line saying `text reading older than one already held` means
the rotator discarded those figures, even if the read finished in a
later cycle. It considers the next plan candidate. For a credit login,
the entry call still decides whether to move. A lower direct reading
still counts because an allowance can reset midweek. See the
[freshness gate](../reference/profile-command.md#rotate-reading-freshness-and-swap-back-damping)
and [Rotate target choice](../reference/profile-command.md#rotate-target-choice).

Target re-reads preserve supplied evidence timestamps. Finishing a re-read
does not make an older observation fresh. Every usage-based swap repeats the
freshness check under the lock, even when identity and eligibility are
unchanged. A stale target becomes unknown without another usage read under
the lock. See the
[reading-time contract](../reference/profile-command.md#reading-time) and
[locked revalidation contract](../reference/profile-command.md#rotate-revalidation).

## Before a sign-in ends

Each Claude sign-in ends at a fixed time, which renewing the login does not
move. `claude auth status` reports it. `amplihack profile usage` and
`amplihack profile rotate status` show each profile's end time in UTC, or
`unknown` when it cannot be read:

```
sign-in ends:
  login-a  2026-12-13T09:00:00Z
  spare    unknown
```

The rotator reads the time by running `claude auth status` for each stored
login that is not excluded, at most once for each change of its login file,
and keeps it. A read that fails is kept as `unknown` with its cause, which
the two views show as `unknown (<cause>)`, for example `unknown (claude auth
status timed out)`; no cycle reads it again. The two views show the kept
times; they start no `claude`, so with no rotator running, and for the live
login after each token refresh, a time shows `unknown`. To read the times
now, or to retry a failed read:

```bash
amplihack profile usage --sign-in-ends
```

It runs `claude auth status` only for a login whose file changed since it
was last read, or whose last read gave no end time, and keeps the result
for both views.

When a known end has passed, usage shows `sign-in ended` in its state and
beside the end time, even if the usage endpoint still answers. JSON uses
the same state and keeps `sign_in_ends` as the reported UTC time. Rotation
status adds `(sign-in ended)` beside that profile's end time. Missing OAuth
tokens, the identity server's specific nonrenewable time-limit refusal,
and a preserved login's needs-sign-in marker also supply ended-login
evidence. The rotator retains the nonrenewable refusal as display evidence
bound to the unchanged login file, including when ownership or inode checks
refuse recovery. This observation supplies no ownership or last-swap proof.
A replacement or in-place sign-in write supersedes it. A replacement login
also supersedes the preserved login's marker. Unknown end times and
generic auth or transport failures alone do not mean the sign-in ended.
For a parked candidate, the same conclusive nonrenewable identity failure
records a file-bound needs-sign-in marker. The file must still match the
metadata captured before the read. Usage and rotation status then show
`sign-in ended` even when its reported end is unknown. Replacement sign-in
material supersedes this marker too; it supplies no recovery authority.
An elapsed reported end is display evidence and a margin input. It does
not prove ownership or authorize automatic recovery.

A nonzero auth-status exit reports a fixed explanation when its bounded
output identifies a missing sign-in, an expired sign-in, a permission
failure or a connection failure. For example, the cause can read
`claude auth status exited non-zero: not signed in`. Unknown failures keep
the general nonzero-exit cause. Raw stdout, stderr, credentials and terminal
control sequences are never printed or saved by this read. These diagnostics
do not authorize ended-login recovery. The existing sandbox, credential
variable removal, noninteractive command and probe deadline still apply.

The rotator runs `claude auth status` with its state lock released, so the
reads hold up no other command. A login already read adds no wait. The
first read after a change runs as many at once as the probes, each within
the probe timeout (120 s): with the default parallelism of 2 to 4, 48
logins with no cached time can delay that cycle by up to 24 to 48 minutes.
The cache survives a restart, so this happens on a new host or after many
login files change, not at every start. Set
`AMPLIHACK_PROFILE_USAGE_PARALLEL` to read more at once. See
[Sign-in end time](../reference/profile-command.md#sign-in-end-time).

The rotator acts on it:

- From `--sign-in-end-margin` (2 hours) before a login's end, it is no
  target. Equality at the boundary and ends already in the past are
  included. The log contains `skip: <name> (sign-in ends within margin)`.
  Margin `0` disables the advance filter and proactive expiry rotation.
  A reported end at or before the current time always excludes a target,
  including an explicit `profile switch NAME`, regardless of usage answers.
- When the live login enters the enabled margin, a swap is due even below
  the usage thresholds, with `reason=sign-in-end`. In that cycle the rotator
  can activate an eligible login whose session is below `--session-at` and
  at or below `--session-at` minus `--margin`. Lifetime preference applies
  after the existing protections. With nowhere to go, the rotator keeps
  the live file and reports `no eligible target`. When the live usage read
  fails, this move also replaces the threshold swap that the failed read
  would give, so a run of failed reads does not hold the login past its
  end. A swap the failed read makes on the last known reading near
  `--session-at` keeps its `reason=projected`, and a threshold
  swap on a usage reading that succeeded keeps its `reason=threshold`, or
  `reason=limit-event` after a limit event in the cycle.
- A known elapsed end remains inside an enabled margin even when usage
  still answers. An elapsed reported end is a scheduling fact. It does not
  prove ownership or authorize [ended-login recovery](#recover-an-ended-live-sign-in).
- On the first cycle that discovers an end inside
  `--sign-in-end-alert-days` (3 days), the log gets an ALERT naming the
  profile and end time. Discovery during a held cycle also alerts in that
  cycle. One more ALERT is due inside the enabled margin. The ledger
  deduplicates alerts for that end time. This applies to a login in use by
  a session, leased or parked, and while the rotator is pinned. Auth-status
  reads run outside the state lock; a fresh locked snapshot checks the
  login file before recording an alert.

Sign in to that profile again to give it a new end time:

```bash
amplihack profile login <name>
```

An end time that cannot be read changes nothing. See
[Rotate sign-in end](../reference/profile-command.md#rotate-sign-in-end).

## Recover an ended live sign-in

A live credential file can lose its OAuth tokens, or the identity service
can conclusively report that its nonrenewable sign-in time limit ended.
Rotation and `amplihack profile switch <name>` can preserve that dead login
and activate an eligible target in the same operation. A network failure,
timeout, malformed response, generic HTTP or authentication failure is not
conclusive evidence and still refuses movement.

Automatic recovery needs both trusted ledger ownership of the named live
profile and the device/inode of the credential file retained from the last
completed swap. Completion and interrupted-swap recovery retain this proof
in optional ledger fields. Older ledgers remain readable, but missing
proof cannot authorize ended-login recovery. The current failed login or
session JSON cannot supply it. A different inode, conflicting ownership,
unsafe directory or changed evidence refuses recovery and explains why.
The watch log reports missing-token transitions once and deduplicates
recovery refusals for the same live profile. A token-state report supplies
no ownership proof and cannot authorize a move.

The rotator's token refresh saves credentials by atomic rename and changes
the file's inode. Every login replaced this way no longer matches the
last-swap proof. If that login later ends, automatic recovery refuses with
`live credential inode differs from the last swap` and leaves the login in
place. A successful refresh or identity read does not rewrite last-swap
provenance. Ordinary swaps still require a fresh identity and record new
proof on completion. Recovery cannot recover any login whose inode changed
after the last swap. An external process, including Claude, that replaces
the file with a different inode reaches the same refusal boundary; its
refresh implementation is not assumed here.

Before activating a target, the swap takes the existing state and refresh
locks and revalidates the evidence. It preserves the dead
`~/.claude/.credentials.json` by rename into its owning profile directory.
The rename retains the file's inode and content. An occupied or unsafe
preservation destination refuses the operation without overwriting login
material. Recovery never substitutes a copy or deletes the dead login.
Incoming identity checks and the target's existing protections still apply.

The ledger records that the preserved login needs sign-in. That state is
bound to the affected file, so a replacement sign-in can supersede it; it
is not a permanent exclusion of the profile. Sign in again with
`amplihack profile login <name>` when ready to replace that login.

With no eligible target, rotation preserves all login material in place,
reports the lack of a target and does not claim successful recovery. An
explicit switch applies the same ownership proof and preservation before
activating the requested eligible target. It still uses the manual switch's
existing capacity policy and sets the default and hold only after success.

## When live usage stops changing

Look for `stale live reading; re-read` in the rotate log. The third cached
(status-line) reading with identical session and week figures and a nonzero
session figure triggers a re-read, as does a reading older than one
interval. A steady zero session reading alone does not, and neither do
identical direct readings: when the status line is not being written, the
cache ages out and the login is read directly each cycle, and the same
figures then mean an idle login, not a frozen cache.

Once a re-read establishes lag, older cached values remain untrusted even if
their percentages change or match the accepted figures. The cache recovers
only when its observation time is at least as recent as the accepted reading
and its session figure has caught up. Session use rises within one
session window, so a lower cached session figure counts as a reset only when
its session reset time is more than an hour later than the last reading's. A
newer observation time is not enough: the status line rewrites old figures
with new times, so a lower cached figure in the same window, or with no
reset time to compare, is read again. See the
[cache recovery contract](../reference/profile-command.md#stale-live-reading).

The `/usage` text can also show figures from before the last reading, with
no time of its own. A text answer whose session or all-models
week is one point or more below the last reading, with no later reset, is
old, unless its session is one point or more above the last reading's in the
same session window, or its session window ends later. An old answer can show
neither, so the lower week is a reset by the login's owner. For
the live login an old answer normally triggers one re-read. A second
such answer counts as a failed read. After an HTTP 429, the rotator
uses the refusal instead, as described below. The
model weeks of an old text answer are not taken as read in the cycle, for the
live login or for a target. Its session and all-models figures do not replace
stored ones whose windows are still open.

If the cycle shows `unknown, HTTP 429`, check the last good figures and
their age. The endpoint may have refused the read while `claude` returned
an older reading or repeated the session and all-models week figures.
The rotator skips another read and carries the last good figures forward
at the highest rate seen in the window. With no session rise, the
[429 age limit and target room rule](../reference/profile-command.md#after-an-http-429)
apply. For example, after 70%, 74% and 78%, repeated fallback answers of
78% leave the rise intact. The text shows whole percentages, so 78% can
also repeat 78.4%. A repeat from the endpoint itself still counts as an
idle reading. No settings change is needed.

If the watch moves while both figures are unchanged, look for a model
week such as `fallback w=98%(Fable)` after the cached figures on the
cycle line of the rotate log. At `--week-at 98`, that model can trigger
a move even if it was already at 98% when no other login had room.
The move can cross organisations with `reason=threshold`. A projection
alone cannot do that.

Each cycle reads the live login itself with passive readings off as well.
A stored reading is the server's figure when it was taken,
up to 300 seconds ago, so it misses any use since then by another host on
the same login. The live re-read uses the configured probe
method with passive readings off. A direct read uses the credentials in `~/.claude` (the rotator
home's `.claude` directory), never the copy stored in
`~/.claude-profiles/<name>`, which is stale or absent while the login is
live. It never refreshes the token and writes no file. Probe modes `auto`
and `text` keep their existing fallback behavior; dry runs use direct reads
only and start no `claude` process.

The live re-read has one probe deadline of its own. All target
confirmations share a separate probe deadline.
Together they can add up to two probe deadlines after measurement: about
240 seconds with the default settings. See the
[re-read limits](../reference/profile-command.md#re-reads).

A live re-read runs after the measurement, but it does not make the
cycle's own candidate readings stale. Every proposed swap still requires
direct confirmation of the selected target. See the
[reading-time contract](../reference/profile-command.md#reading-time).

While the cache stays behind, the frozen count keeps rising on the cached
figures and the rate history takes only the re-read figures, so the
rotator reads the login again on every cycle and never treats the lower
cached figure as a new session window. See the
[frozen-count rules](../reference/profile-command.md#stale-live-reading).

For example, cached 63% does not replace direct evidence of 65%, 68% and
71% under the cache recovery rule. A failed re-read does not make
the older cache current, and it does not make a frozen reading trusted
again either: the frozen count is kept, so the next identical reading is
read again. If accepted recent usage, over at least one interval, projects
to `--session-at` by the next cycle, the rotator
swaps now with `reason=projected`, provided a target qualifies. When the
re-read fails or answers with older figures, the rotator projects from the
readings it holds, as far ahead as after a good reading, so a login that was
rising quickly is moved by where it will be at the next cycle. A projected
or substituted swap never crosses organisations: it is decided with the
need of the reading as measured, so a crossing waits for that reading to
reach a threshold (see
[outlook and organisation affinity](../reference/profile-command.md#outlook-and-organisation-affinity)). A status line that keeps rewriting 66% gets a re-read on its third identical
reading. If the re-read fails, a flat 66% alone does not trigger a swap at
`--session-at 70`, even with `--margin 5`. Without a limit event or other
evidence of high use, the login stays. A rise projected to reach the threshold
by the next read can trigger a swap if a target qualifies. A failed first
probe near the threshold (within `--margin` of `--session-at`, or projected to
reach it) only changes timing: the
failed-probe swap is made at once when its own target beats 70% by the
margin and is not in another organisation, and otherwise after three
failures as usual. The last reading counts only
while its session window can still be open, and for five hours at most. See the
[live freshness reference](../reference/profile-command.md#rotate-live-reading-freshness).
A steady low rate stays below the threshold.

Use the existing `--interval`, `--session-at` and `--margin` settings;
there is no separate freshness toggle. Frozen-reading detection and rate
history persist across cycles in `watch`, including background runs started
with `start`. A one-shot command or dry run starts with empty history and
can re-read an old observation, but cannot detect freezing across cycles
or project a rate.

## When the live login cannot be measured

If recent accepted evidence places the login near its threshold, and the
swap target has at least `--margin` more headroom than the live login
would have at its last known use or at `--session-at`, whichever is
higher, the
[live freshness rule](../reference/profile-command.md#failed-or-stale-reading-near-the-threshold)
makes the failed-probe swap on the first failure, unless an API key in
your home files would fail every login's probe (see the
[API-key login check](../reference/profile-command.md#api-key-login-check)).
Otherwise, the
failed-probe damping below applies unchanged: a near-threshold reading
never stops the failed-probe swap after three failures.

If the probe of the live login fails, the rotator cannot tell whether the
account is near its limit. A failure that follows whichever login is live
would otherwise make it swap on every cycle. So a failed live probe leads to
a swap only on the **third failure in a row**. Until then the rotator stays
and logs why.

A live read that answers HTTP 429, or that is declined under the retry
deadline an earlier 429 set, is not counted as a failure and never leads to
this swap, however many come in a row. The rotator stays and logs
`stay: live read answered HTTP 429, not counted as a failed probe`. A limit
handed to the cycle, such as a step's limit stop, still moves it. So does
what the rotator already knows of a live plan login whose read failed,
HTTP 429 or any other failure: a step's limit
record for a counted model that still stands, or a last good reading with
the session, the all-models week or a counted model's week at 100%. The
cycle then moves in that cycle to a plan login with room for that model, as
after a good read, and the swap line ends with the reason, for example:

```
2026-10-20T09:00:05Z stay: live read answered HTTP 429, not counted as a failed probe
2026-10-20T09:00:10Z note: login work hit its Fable limit; no room for Fable until 2026-10-23T09:00:00Z (not blocked)
2026-10-20T09:00:10Z swap work->spare live unknown, HTTP 429, last s=10% w=40% cached=15s target s=0% w=20% reason=threshold; the live login's read failed and it hit its Fable limit until 2026-10-23T09:00:00Z
```

Without such evidence a failed live read is decided as below. Two live
logins are not given this exception: the credit fallback
(`--credit-fallback`), and a login whose sign-in ends within
`--sign-in-end-margin`. On those a 429 read counts as any failed probe, and
a login whose sign-in is ending is left on the first such cycle when a
target in its organisation has session room, and otherwise on the third
failed read in a row. On both, after a live 429 a target the
cycle has already read with room is taken on that read, and any other
candidate is read. The move is made unconfirmed, on a candidate's last good
reading, only when no candidate is confirmed with room, and never onto one
whose read did not answer while another's answered. See
[Rotate confirmation](../reference/profile-command.md#rotate-confirmation) and
[Rotate failed live probes](../reference/profile-command.md#rotate-failed-live-probes).

The post-swap hold (`--hold`) does not keep a live login whose probe has
failed three times in a row: the hold is for logins that can both run, and
the failures are the event that ends it. No timer is added or shortened.
A swap made inside the hold ends its line with
`; hold ended: live probe of <login> failed <n> times in a row`. In this
example the new live login fails too. The count starts again after the swap,
and the third failure comes inside the hold:

```
2026-10-20T09:00:05Z cycle live=work work:failed personal:s=20%,w=35% spare:s=0%,w=12%
2026-10-20T09:00:05Z stay: live probe failed (1/3)
2026-10-20T09:10:05Z stay: live probe failed (2/3)
2026-10-20T09:20:05Z swap work->spare live failed target s=0% w=12% reason=failed-probe
2026-10-20T09:30:05Z stay: live probe failed (1/3)
2026-10-20T09:40:05Z stay: live probe failed (2/3)
2026-10-20T09:50:05Z swap spare->personal live failed target s=20% w=35% reason=failed-probe; hold ended: live probe of spare failed 3 times in a row
```

The count is kept by the running `watch` process. It goes back to zero when
the live login is measured, after any swap, and when the rotator restarts.
A 429 read leaves it as it was, neither raised nor reset.
The one-shot `amplihack profile rotate` counts every failure as the first, so
it never swaps because of a failed probe alone. The rotator swaps for this
reason at most once every three cycles.

A failed probe of a *candidate* is not part of this count; see
[When probes fail](#when-probes-fail).

A probe that timed out or could not run shows as `<name>:failed` in the
cycle line, never as a percentage, and writes
`warning: rotate: probe of <name> timed out` (or `failed: <reason>`) to
`rotate.err`. A profile with no login to use is the one exception: it shows
as `<name>:failed` but writes no warning line, to stderr or to `rotate.err`;
see [Logins with no token](../reference/profile-command.md#logins-with-no-token).
The failed read does not confirm that profile. The rotator does not count or
record it as exhausted, and probes it again on the next cycle.
A probe that timed out or could not run leaves that plan login's usage
unknown, so while it lasts the rotator does not move onto
[usage credits](#use-usage-credits-when-every-plan-login-is-exhausted); see
[When a plan login cannot be measured](#when-a-plan-login-cannot-be-measured).
A profile with no login is not unknown: it is read as `not_logged_in`, as
when `claude` reports it, so it does not stop the move onto usage credits.
A login that reached a limit shows the figures its probe read, with the
window that ran out never below `100%`, so `work:s=100%,w=62%` is a login at
its session limit with 38% of its week left. A login at its weekly limit
shows `w=100%` and the session it read, for example `s=30%,w=100%`, and
`w=?` means no weekly figure was read. Either way the login has headroom
0 and is not chosen until the window resets. See
[Exhausted figures](../reference/profile-command.md#rotate-exhausted-figures).

A login whose read had not finished when the cycle stopped waiting shows as
`<name>:unknown, still running`. Its usage is unknown for that cycle, as for
`failed`, and the next cycle uses the result when it arrives; see
[Readings that take longer than a cycle](#readings-that-take-longer-than-a-cycle).

To see why a probe fails, run `amplihack profile usage --raw`. If the state
is `timeout`, see
[When the host is heavily loaded](#when-the-host-is-heavily-loaded).

## When probes fail

A probe that gets no reading says nothing about a login's usage. When the
usage service answers HTTP 429, the connection fails, the login's identity
cannot be read, or a probe times out or is still running, the rotator counts
that login as *unknown*. It never counts it as exhausted. The cycle line shows
the probe's own error beside the login it was for:

```
2026-11-22T00:02:05Z cycle live=work work:s=100%,w=71% login-al:unknown, HTTP 429, last s=78%,w=92% 41m ago login-ar:unknown, HTTP 429 login-bf:failed
```

| Shown as | Cause |
|----------|-------|
| `unknown, HTTP 429` | The usage service rate-limited the probe. |
| `unknown, transport` | The connection failed or dropped. |
| `unknown, timeout` | The probe timed out. |
| `unknown, still running` | The read had not finished when the cycle stopped waiting. |
| `unknown, probe error` | Any other failure of the probe itself. |
| `failed` | The login itself has a problem: its token expired or was refused, or it has no login. It is not chosen. |

For an unknown login, the rotator uses its last good reading and any limit
handed to the cycle, so a login that is known to have room stays a candidate. The last good
reading is the newest line for that login in the
[usage history](../reference/profile-command.md#usage-history), used only if it
is at most 5 hours old and its weekly reset has not passed. It is shown as
`last s=<n>%,w=<n>% <m>m ago`. The rotator adds no retry loop and no backoff
timer: it asks again on the next cycle.

A last good reading can rank a login but does not confirm it: a swap normally
waits for a successful read made in this cycle. The exception is a live login
that cannot run (a limit handed to the cycle, a plan login whose session or
all-models week is at 100%, or a live 429 when the move is already due). When
no candidate is confirmed with room, it can be moved onto one whose read
failed, on that candidate's last good reading, and the swap line says
`unconfirmed`. A live credit login with a limit takes this move only after a
429 in the cycle. A full window is no limit on it: it stays on credits when no
plan login is confirmed with room and no other credit login takes the work.
This is never done onto a candidate whose read did not answer while another's
answered; the other conditions are under [Rotate
confirmation](../reference/profile-command.md#rotate-confirmation). When the
live login has no room, no candidate is confirmed, at least one was rejected on
an unknown or superseded reading, and neither that move nor the credit fallback
is possible, the cycle writes `stay: no candidate confirmed by a fresh reading`
and a hard ALERT, which pauses session resumes until a later cycle finds room.
When the live login still has room, the ALERT is advisory and the cycle stays.
When every rejection showed no room, the [no-target
line](../reference/profile-command.md#rotate-no-target) is written instead.

When no login has a usable last good reading, the line says how many are
unknown, and why, and does not claim that no login has capacity:

```
2026-11-22T00:02:05Z ALERT: no capacity known live=work s=100% w=71% (candidates: 2 unknown (HTTP 429), 1 failed)
```

Use `amplihack profile usage --raw` to see the probe's answer for one login. The
rotator's own warning for each failed probe goes to `rotate.err`. When the
usage endpoint declines a login's reads with HTTP 429 and gives no retry
deadline, `rotate.err` also has one
`warning: rotate: probe of <name>: http 429 (no retry deadline)` line at the
start of each run of such answers, so you can tell it from a 429 with a
deadline.

## When the host is heavily loaded

The rotator measures each login as
[`profile usage`](claude-profiles.md#check-usage-across-profiles) does:

1. it uses a reading stored in the last 300 seconds, if there is one: by
   the status line, by `profile usage`, or by the rotator's own earlier read
   (a build that does not know the `direct` source cannot read them,
   so restart each running rotator after upgrading; see
   [Older builds and `direct` readings](../reference/profile-command.md#older-builds-and-direct-readings));
2. otherwise it asks Anthropic's OAuth usage endpoint directly, with the
   login stored in the profile, which takes well under a second and starts
   no `claude` process;
3. only if that fails does it start `claude`, first with a `get_usage`
   request and then with `claude -p /usage`.

The last step is the slow one. Without help, `/usage` reads every
transcript the profile can see, which can take a minute or more of CPU on a
busy host. On Linux with a usable `bwrap`, each probe runs with an empty
folder over the shared `projects`, so it has no transcripts to read, and
every probe passes `--no-session-persistence`, so it adds no log of its own.
Without `bwrap`, the rotator writes one `note:` line to `rotate.err` and
probes with the flag alone; installing `bubblewrap` brings the sandbox back
after a rotator restart. See
[Probe sandbox](../reference/profile-command.md#probe-sandbox). A profile
marked as overflow is always probed with `/usage` alone, because only
`/usage` shows a used-up spend limit. So each login's `claude` probe gets
120 seconds, and only a few run at once: between 2 and 4, fewer as the load
average rises towards the number of CPUs. Direct reads have their own
bound, 8 by default. The live login counts as one of each. The formula is
in the [reference](../reference/profile-command.md#probe-parallelism).

If probes still time out, give them longer, run fewer at once, or both. The
rotator reads these variables from the environment it was started in, so
set them in the shell that starts it, then restart it:

```bash
export AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS=300
export AMPLIHACK_PROFILE_USAGE_PARALLEL=1
amplihack profile rotate stop
amplihack profile rotate start --interval 120 --session-at 70
```

A rotator that a launch [started automatically](#start-the-rotator-automatically)
has that launch's values, so restart it the same way. Changing a variable
in another shell does nothing to a running rotator.

| Variable | Values | Default |
|----------|--------|---------|
| `AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS` | `1` to `600` seconds | `120` |
| `AMPLIHACK_PROFILE_USAGE_PARALLEL` | `1` to `16` | derived from CPUs and load |
| `AMPLIHACK_PROFILE_USAGE_DIRECT_PARALLEL` | `1` to `16` | `8` |
| `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS` | `0` to `3600` seconds; `0` turns passive readings off | `300` |
| `AMPLIHACK_PROFILE_USAGE_PROBE` | `direct`, `auto` or `text` | unset: passive, direct, then `claude` |
| `AMPLIHACK_PROFILE_USAGE_API_BASE` | an `https://` URL, or `http://` on a loopback address | `https://api.anthropic.com` |
| `AMPLIHACK_PROFILE_USAGE_TOKEN_URL` | an `https://` URL, or `http://` on a loopback address | `https://platform.claude.com/v1/oauth/token` |

On an idle host with many profiles that need `claude`, a higher
`AMPLIHACK_PROFILE_USAGE_PARALLEL` makes each cycle shorter.
`AMPLIHACK_PROFILE_USAGE_PROBE=direct` starts no `claude` to measure a
login: a login whose direct read fails reads as failed for that cycle, and
overflow logins always do, with `direct read: overflow needs /usage`, so the
rotator never moves onto one. The one `claude` it still starts is the
spend-limit check of a held cycle whose pinned live login is an overflow
profile; see [Pin and overflow](../reference/profile-command.md#pin-and-overflow). `AMPLIHACK_PROFILE_USAGE_PROBE=auto` reads with `claude` first
(the `get_usage` request, then `/usage`), and `text` uses
`/usage` alone; use them only if the direct read gives wrong figures (see
[Compare the two probe methods](claude-profiles.md#compare-the-two-probe-methods)),
because every probe then starts `claude`. An empty value is treated as
unset. An invalid value is reported once per cycle in `rotate.err` beside
the log, and the default is used instead.

When a direct read fails and the login is measured with `claude` instead,
the rotator writes nothing about it to its log or `rotate.err`; the cycle
line shows the figures as usual. To see why a login fell back, run
`amplihack profile usage --raw <name>`.

The direct read may refresh a candidate's expired token, under Claude's own
refresh lock, and write the new token back to that profile's
`.credentials.json`. It never refreshes a login lent to or from another
directory; `claude` does that itself. The login in `~/.claude` is refreshed
once per cycle only when its token has already expired, so that its
[identity can be read](../reference/profile-command.md#an-expired-live-login).
The details are in the
[reference](../reference/profile-command.md#token-refresh).

### Readings that take longer than a cycle

A cycle does not wait for every reading. It waits until 2 seconds before
`--interval` is up, counted from the start of the cycle, and at least
1 second. A login whose reading has not finished by then shows as
`<name>:unknown, still running` in the cycle line and counts as unmeasured
for that cycle. Its reading keeps running, and the next cycle uses the
result; no second reading of that login starts while one is outstanding.
With `--interval 120`:

```
2026-11-01T10:00:00Z cycle live=work work:s=41%,w=30% spare:unknown, still running third:s=5%,w=12%
2026-11-01T10:02:01Z cycle live=work work:s=43%,w=30% spare:s=0%,w=8% third:s=5%,w=12%
```

A reading still outstanding after twice the probe deadline plus 5 seconds
(245 seconds by default) is given up, and the next cycle starts a new one.
When the rotator stops, it waits a little over the deadline for any token
refresh in progress, so that it does not leave Claude's refresh lock
behind.

Cycles do not overlap: the next one starts after the previous one ends,
when a new limit is recorded in the ledger, a recorded reset falls due or
`--interval` seconds have passed, whichever comes first. A ledger write that
leaves the recorded limits as they were does not start one. A cycle after a
limit record or a reset reads the live login, takes the other logins' figures
from their last reading while it can still stand, and reads the login it
chooses before it swaps. A cycle after `--interval` reads the live login,
then the other logins one at a time. It first rechecks logins whose windows
have reset, starting with the earliest future all-models week end rounded
to the nearest hour. Missing and elapsed ends come last in this group.
Lower weekly use breaks ties, then name. The watch then reads candidates
whose readings still show room in target order, including weekly renewal.
With no swap due, the watch can stop at the first confirmed candidate.
When a swap is due and the live login can still run, the watch compares
all the plan logins it can read. When a limit event, a full session or
all-models week, or evidence after a failed read shows the live login
cannot run, the watch stops at the first confirmed plan login with enough
room. That can mean just two reads, including the live login.
The `wake: swap due` line reports the plan reads and why the walk stopped.
The watch normally skips logins whose last reading shows a full session or
a spent week until the recorded reset, but rechecks the oldest such reading
unless the live login has a limit event.
When none has room, for example in a rotator that has just started, a cycle can
still read every login its last readings do not rule out. A login whose read
answers HTTP 429 is passed over for the next one. See
[Rotate wake](../reference/profile-command.md#rotate-wake).

Each cycle stores the readings it took, and later cycles use a stored
reading while it is younger than `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS`
(300 seconds by default). With `--interval 120`, a login is therefore asked
afresh only about every third cycle. A stored reading can rank a login, but
the rotator does not swap to it on that reading alone: a target read more
than 300 seconds ago, earlier than the live login, or not strictly after
its applicable recorded swap-away time, is read again first (the way
`AMPLIHACK_PROFILE_USAGE_PROBE` says, so never directly under `auto` or
`text`), and a login it left full is not
chosen again until a later reading shows room under the existing rules.
The recorded time includes the previous login's last swap and retained
exhaustion-damping entries for other candidates. These records have the
existing retention limits; they are not a complete login-use history.
The `reread:` and `damp:` log
lines show this; see
[Rotate reading freshness and swap-back damping](../reference/profile-command.md#rotate-reading-freshness-and-swap-back-damping).
For the rotator to react sooner, lower the age in the shell that starts it:

```bash
export AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS=100
amplihack profile rotate stop
amplihack profile rotate start --interval 120 --session-at 70
```

A value just under `--interval` makes every cycle ask each login again, at
the cost of one direct read per login per cycle; `0` does the same and also
ignores the status line's own readings.

## Remove logs left by old usage probes

A `claude` usage probe run without `--no-session-persistence` leaves a small
session log in `~/.claude/projects/<encoded home>`, for example
`~/.claude/projects/-home-you`. Thousands of them slow down any `/usage`
run outside the sandbox. To remove them:

1. Check that no interactive `claude` session is open in your home
   directory. A session that has so far run only `/usage` looks like a
   probe log and would be removed.
2. List what would be removed:

   ```bash
   amplihack profile prune-probe-logs --dry-run | wc -l
   amplihack profile prune-probe-logs --dry-run | head
   ```

3. Remove them:

   ```bash
   amplihack profile prune-probe-logs
   ```

   ```
   removed 2467, kept 312
   ```

Only logs that hold the `/usage` command and nothing else are removed;
anything with a prompt, a reply, another command or a line that cannot be
read is kept. Claude names the project folder after the directory the
rotator was started in, so if you started it outside `$HOME`, the logs are
in that directory's folder. To clean another folder, pass `--dir`:

```bash
amplihack profile prune-probe-logs --dir ~/.claude/projects/-home-you-src --dry-run
```

The rule is in the
[reference](../reference/profile-command.md#prune-probe-logs).

## Which profiles can take over

A profile is skipped as a target when:

- it is the live profile;
- it has no `.credentials.json` of its own that can be moved (a regular file
  owned by you with one link);
- it is in the auto-switch exclusion list
  (`amplihack profile auto-switch exclude --add <name>`);
- a Claude session is running with that profile's directory as its
  `CLAUDE_CONFIG_DIR`, because moving its login would break that session;
- auto-switch has its login on loan to, or parked away from, another
  session.

To keep a profile out of rotation for good, exclude it:

```bash
amplihack profile auto-switch exclude --add review
```

A profile marked as overflow is taken over only by the rules in
[Use usage credits when every plan login is exhausted](#use-usage-credits-when-every-plan-login-is-exhausted),
never as an ordinary target.

### Exclude the logins named in a shared file

When several hosts share logins, the list of logins this host must leave
alone can live in a file kept outside amplihack, one profile name per line.
amplihack reads the file; keeping it up to date on each host is up to you.

Name the file in `<root>/.auto-switch` with an `exclude_file=` line, added by
hand after the other keys, or with `AMPLIHACK_CLAUDE_EXCLUDE_FILE`, which
wins when it is set and not empty. A relative path is taken from the profile
root. A rotator that is already running keeps the variable it was started
with, so `profile usage` run from a shell with another value can apply a
different list. The `exclude_file=` line is read afresh at each cycle by
every command, so prefer it when a watch rotator runs.

```bash
printf 'shared\nreview-2\n' > ~/.amplihack/claude-profiles/shared-exclude
chmod 600 ~/.amplihack/claude-profiles/shared-exclude
echo 'exclude_file=shared-exclude' >> ~/.amplihack/claude-profiles/.auto-switch
```

From the next cycle, the rotator, `profile usage` and `profile verify` treat
every name in the file as if it were in the `exclude` list: it is never
probed, read or chosen. Blank lines and lines that start with `#` are
ignored. Every other line must be one profile name; a line such as
`review,shared` or `shared  # retired` makes the whole file unreadable.

The file must be a regular file of yours that group and others cannot
write. When it is missing, unsafe or has an invalid line, the local `exclude` list still
applies, rotation goes on, and the rotate log and the stderr of
`profile usage` say so with `shared exclude file unreadable or unsafe`.
An `amplihack` binary that does not know `exclude_file=` counts the file as
damaged and exclude every profile, so upgrade every binary that uses the
root first, or use the variable. The full rules are in
[Shared exclude file](../reference/profile-command.md#shared-exclude-file).

### Share each rotator's live login

Rotators on several hosts can serve the same logins. Two hosts on one login
spend it about twice as fast. Give every rotator the same shared directory,
and each one ranks a login that another rotator is live on after every
candidate that has room:

```sh
amplihack profile rotate start --shared-live-dir /srv/rotate-live
```

`AMPLIHACK_ROTATE_SHARED_LIVE_DIR` sets the same directory when the flag is
not given; an empty value counts as unset. The path must be absolute. `start`
passes the directory to the background `watch` as a flag, and so does a
rotator that autostart starts, which takes it from the launch's environment
as it takes its other settings. An empty flag or a relative path stops
`start` with an error naming the flag or variable. An autostart launch
whose environment holds a relative path goes on and exits as usual, but
starts no rotator, and the error is written to `rotate.err` only. That host
then has no rotation, and nothing on the terminal says so: check
`rotate.err` for an `autostart: failed:` line.

As soon as the rotate lock is released after each cycle, and once when the
watch starts, a rotator writes its live login to one file of its own in the
directory, named by a hash of its profile root and its host, as
`{"version":1,"live":"<profile>","at":<epoch>}`. A cycle held by a `profile
switch` pin writes it too. The rotator reads the other files before it reads
usage. If it plans a swap, it checks the files again before confirming the
target and updates its choice if the set of live logins has changed.

Just before the swap, the rotator checks the files once more under the
rotate lock. If another rotator has taken the target since the previous
check, it prefers a free alternative with room confirmed in this cycle.
The watch can confirm several logins during its walk. One-shot
`profile rotate` reads every candidate but usually confirms only its
chosen target, so it rarely has an alternative at this check.

The rotator makes no usage request or entry call under the lock. It can
only take a replacement that needs no further credit or model entry call.
If no replacement qualifies, the rotator keeps the original target as
long as it still passes revalidation. That lets the
rotator move off a login with a limit event in the same cycle, even when
all the plan logins are above the week ceiling.

An upgrade is the exception. Without a qualifying replacement, the rotator
stays on the current login. If a missing call prevents entry, look for
`revalidate: staying because login` in the log to see which login and
which check. The shared directory reserves nothing, so two rotators can
still take the same login.

When the watch starts, it logs whether sharing is on and which folder it
uses. `rotate status` prints the folder as `shared live dir:`.

In the watch's read order and in target selection, a login live elsewhere
ranks after every other candidate of its kind with room in its organisation
group. The rotator takes it only when no other qualifying candidate of
that kind in that group has room. The kinds are the order of
[weekly room above the
ceiling](../reference/profile-command.md#weekly-room-above-the-ceiling): a
login under `--target-week-max` that is live elsewhere and has room is taken
before a free login above it. Above the ceiling a plan login live elsewhere
still comes before the named credit fallback. A login live elsewhere is
never left out. Room here means model room and a session below
`--session-at`. When choosing an upgrade while its own login still has
room, the rotator stays if the best candidate is already live elsewhere.
The record applies within the organisation group the rotator takes its
target from, which is chosen first. A missing directory, an unreadable file or malformed content
counts as not live elsewhere, with one `skip:` line in the rotate log naming
the folder or file and the reason, written again only when it changes, and
a failed write is logged and never
stops rotation. Records do not expire: no rotator reads `at`, which is there
for you. A rotator that crashes, or moves to another profile root, leaves its
file, and that file keeps its login ranked after every other login of its kind with room on
every other rotator until you delete it. Delete such a file by hand.
`--dry-run` reads the folder once, before its usage
reads, so its report can differ from the next cycle's when another
rotator's record changes during those reads. It writes nothing and prints its `skip:`
lines. Without the setting, nothing is read or written and the ranking is
unchanged.

The shared directory must meet three conditions:

- A login carries the same profile name on every host. Records hold profile
  names and are matched by name, so a login named differently on two hosts
  is not seen as the same login.
- Only the users that run the rotators can write to the directory. A record
  is written through a temporary file with a predictable name, which follows
  a symbolic link.
- No two rotators share both a profile root path and a host name. The file
  name is a hash of the two, so two such rotators would write one file and
  each take the other's record for its own. A rotator that cannot read its
  host name writes no record and logs one line saying so.

## Read the log

The cycle's `w=` figure is the same weekly maximum used for the decision.
When a model week decides, its label follows the percentage, for example
`w=100%(Fable)`. An all-models maximum has no model suffix. With
`--models Opus,Sonnet`, an entry such as `s=0%,w=80%,not-counted=98%(Fable)`
means the 80% week decides. The last field shows the omitted Fable week. Equal maxima
prefer all-models, then models in label order. The all-models reset window
remains separate from the deciding model week. A model figure that was not
read in this cycle is followed by its age, for example
`w=97%(Fable),model-cached=1260s`. To inspect the age of a
retained model observation, use its `observed_at` in the usage JSON; later
passive readings do not refresh that time.

The log is `<root>/.auto-switch.d/rotate/rotate.log`. Each line is a UTC time
and a message. When it passes 1 MiB it is renamed to `rotate.log.1`, replacing
the previous one.

```
2026-10-18T13:00:05Z cycle live=spare spare:s=4%,w=13% personal:s=20%,w=35% work:s=88%,w=41%
2026-10-18T17:10:05Z swap spare->personal live s=86% w=30% target s=0% w=36% reason=threshold
2026-10-18T19:40:05Z ALERT: no profile has capacity live=personal s=97% w=52% (candidates: 2 exhausted)
2026-10-18T19:50:05Z skip: state lock busy
2026-10-20T09:00:05Z stay: live probe failed (1/3)
```

A login at its session limit keeps its weekly figure in the log. Here
`work` used its five-hour window with 62% of its week used, and the rotator
moved to `personal`:

```
2026-11-01T14:40:05Z cycle live=work work:s=100%,w=62% personal:s=20%,w=35%
2026-11-01T14:40:05Z swap work->personal live s=100% w=62% target s=20% w=35% reason=threshold
```

To follow one login's weekly use across cycles, including cycles where it
was exhausted:

```bash
grep -oE ' work:s=[0-9]+%,w=[0-9]+%' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

To see only swaps and alerts:

```bash
grep -E ' (swap|ALERT:) ' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

To see why the rotator did not move, add the `stay:` lines it writes when a
login has room but no other login has enough more, and the `reject:` lines
for a target whose fresh reading showed no room:

```bash
grep -E ' (swap|ALERT:|stay:|reject:) ' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

```
2026-11-22T05:48:27Z stay: live room 14, best other login has room 12, a move needs 17
2026-11-23T09:14:02Z reject: login-al no room on a fresh reading
```

The `cycle` line also says why each login was left out: `unknown, HTTP 429`,
`above ceiling 95%`, or `hit its week limit this cycle`.

When the owner of a login has its allowance reset before the window ends, the
watch sees it without a restart: each cycle reads one login that it would
otherwise leave out unread. A `reset:` line names the login once a second
direct reading confirms the lower figure, or a `/usage` text with a higher
session, or a later session window, shows a lower week, and what ended with it.
For a login with no highest
reading in the ledger, one direct reading below the week the watch last read is
enough:

```
2026-12-22T09:20:05Z reset: work allowance reset before its window's stated end, seen in two direct readings; ended: week peak 100%
```

A login that only a recorded limit on one model keeps out is read by its
`/usage` text in its turn. When the text shows that model's week below
`--week-at`, the record ends:

```
2026-12-22T09:25:05Z unrecord: Fable limit on login-b ended; a later reading shows its Fable week below --week-at
```

See
[A login reset before its window ends](../reference/profile-command.md#a-login-reset-before-its-window-ends).

`change:` lines record who changed the autostart setting or the auto-switch
toggle; see [See who turned rotation off](#see-who-turned-rotation-off).

The same ALERT is written to the log once. It is written again only after
something changes: a swap succeeds, a cycle needs no swap, or the reason
changes. The one-shot `rotate` still prints it on every run. The ALERTs for a
[manual `/login` in `~/.claude`](#after-a-manual-login-in-claude), their `fix`
lines, refusals caused by missing or conflicting trusted identity, the
`has no login anywhere` line and the
[exhausted-while-off](#see-who-turned-rotation-off) ALERT are the exception:
they are written on every cycle until the problem is resolved. A profile's
`no oauth token` state is an exception, whether live or a candidate:
the log reports it once when first observed, then writes
`note: OAuth token present for profile <name>` once
a trusted file explicitly shows a token. An optional swap declined for the
identity-read allowance writes a `note: swap declined` line with its reason
and target. See [Identity read budget](../reference/profile-command.md#identity-read-budget).

The log contains profile names, percentages, fixed text and, in `recovered:`
and `fix` lines, paths under your home directory and the profile root.
`change:` lines also contain a redacted parent command line and run ids.
The log never contains
account IDs, e-mail addresses, tokens or Claude's output.

### Hand-change notes and alerts

These lines come from the check for a
[manual `/login` in `~/.claude`](#after-a-manual-login-in-claude). The
rotator reads the OAuth profile endpoint with the login in `~/.claude` and
with each profile's own login, and compares their account identities.
Session JSON and usage reset times cannot establish ownership. Hand-change
recovery does not run for 10 minutes after a swap (`SWAP_GRACE`, 600
seconds); swap authorization still checks trusted identity during that time.

To see only these lines:

```bash
grep -E ' (note: |recovered: |ALERT: (the account in ~/.claude |~/.claude holds the same )|fix [0-9]+: )' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

| Line | What it means | What to do |
|------|---------------|------------|
| `note: ~/.claude holds the same account as profile <M> (ledger names <L>); nothing moved, the next cycle reads again` | First of two readings. The cycle does not swap. | Nothing. The next cycle reads again. |
| `note: cannot tell whose login is in ~/.claude (live=<L>): <why>; nothing moved` | A failed read, more than one match, or an account that is not the recorded one. Required uncertain evidence blocks login movement and ledger relabeling. | Nothing, unless it persists; then see the `<why>`. |
| `recovered: ~/.claude and <M> held the same account; kept ~/.claude, moved <M>'s copy to <path>; recorded <M> as live` | Two readings matched and `<L>` keeps its own login, so `<M>`'s copy was moved to a backup. | Nothing. |
| `ALERT: ~/.claude holds the same account as profile <M> on two readings (ledger names <L>), but <L> has no login of its own, so recording <M> would leave <L> with no login anywhere; nothing moved, no swap` | The only-login rule refused. Both logins stay. | Follow `fix 1` or `fix 2`. |
| `ALERT: the account in ~/.claude is not the one the ledger names (live=<L>); profile <M> holds the same account and has its own login; recovery refused: <reason>; no swap` | Two readings matched, but a check before the move failed. | Follow its `fix 1` line. |
| `ALERT: the account in ~/.claude is not the one the ledger names (live=<L>); no swap` | A suspicion is open, so the cycle does not swap. The identity refusal remains visible on each affected cycle. | Nothing; it follows a note or ALERT above. |

The `<why>` of a cannot-tell note is one of:

| `<why>` | Usual cause |
|---------|-------------|
| `~/.claude identity read failed: <cause>` | The lookup failed, and `<cause>` says why: for example `http 429` (wait), `http 401` (log in again), `token expired` (the refresh failed; see its `refresh:` line) or `directory not private` (see the [directory rule](../reference/profile-command.md#login-directory-rule)). All causes are in [Identity read causes](../reference/profile-command.md#identity-read-causes). |
| `profile <P1> not read (<cause>), <P2> not read (<cause>)` | Those profiles' lookups failed, each for the cause shown. |
| `it holds the same account as more than one profile (<M1>, <M2>)` | Those profiles hold the same account; keep it in one of them. |
| `it holds the same account as profile <M>, which is not the account recorded for <M>; run amplihack profile verify` | `<M>`'s folder holds another profile's login. See [Check which account each folder holds](#check-which-account-each-folder-holds). |
| `it holds an account other than the one recorded for <L>; run amplihack profile verify` | `~/.claude` holds an account no profile's own login holds, and not `<L>`'s. Usually a `/login` to a new account. See [Check which account each folder holds](#check-which-account-each-folder-holds). |
| `the reads ran out of time` | The reads took more than 30 seconds in all. |
| `the last swap time is later than now` | The clock went back. Recovery stays off until 10 minutes after the last swap time. |

A note is written once and not again until its text changes, so a lasting
cause writes one note, not one per cycle. When uncertainty blocks a
required ownership check, its identity-refusal ALERT still repeats on
every affected cycle. ALERT and `fix` lines are written on every cycle
while they hold. None of these lines holds a token, an
account ID or an e-mail address. The full rules are in
[Rotate hand-change recovery](../reference/profile-command.md#rotate-hand-change-recovery).

## Resume sessions stopped by a usage limit

A swap only helps a session that sends another request. When a turn ends
on a usage limit, amplihack's `limit-resume` hook waits for the rotator to
swap `~/.claude` to a login with room, then continues the session.
When the session runs on `~/.claude` and stopped on the rotator's live
login, the hook first tells the rotator about the stop, so the rotator
moves at once instead of at its next reading. This matters
when another host uses the same login: this host's rotator cannot see that
use until it reads the login again. The hook tells the rotator about a
repeat of a stop it has already seen, and about a stop in a print-mode
session, which it then leaves without a wait. A print-mode
recipe step that amplihack supervises is the exception: the supervisor
records that step's limit itself, by the step's own model, and the hook
leaves it alone (see
[usage-limit waits](../reference/usage-limit-waits.md)).

For a session that runs in tmux, the hook answers the usage-limit menu
itself. It runs inside the session's own process tree, and once the rotator
reports a login with room it finds its pane and proves that the pane is the
terminal of its own Claude Code. The pane is `$TMUX_PANE` when that is set.
Otherwise the hook looks for the single pane on its session's terminal with
one read-only `tmux list-panes -a`. A found pane gets the same proof as a
named one. The hook then reads that pane
once to check it is showing a screen the keys answer. It then types Esc,
Ctrl+U, `continue` and Enter into that pane. Esc is the key that dismisses
the usage-limit menu and the timed wait, which hold the input. The hook acts
on its own session's pane only, and never targets any other pane.
Its own run against a live usage limit is not confirmed; see
[The keys it sends](#the-keys-it-sends).

When the hook cannot prove the pane, cannot recognise what the pane is
showing, or the session does not run in tmux, it sends nothing to the
terminal and falls back to the exit `2` wake. In a
standing session, that wake does not reliably release the menu, so the owner
[continues that session by hand](#continue-a-session-yourself). The hook
logs which case applied, and [Verify a wake](#verify-a-wake) shows how to
read it.

You need:

- Claude Code 2.1.306 or later (`claude --version`). For an older `claude`,
  `amplihack install` leaves the hook out and says so: Claude Code before
  2.1.78 does not know `StopFailure` and ignores a settings file that names
  it. If the hook is already registered, the next `amplihack`
  launch of Claude Code removes it, and an automatic re-stage after an
  upgrade warns and names `amplihack install`. Launches of copilot or codex
  do not check the `claude` version and leave the file as it is.
- Linux. On any other system the hook cannot watch for the swap and ends as
  `watch-lost` without resuming.
- `amplihack install`, which registers the
  hook in `~/.claude/settings.json`.
- Auto-switch on, and a rotator from the same version running. A rotator that
  does not write the swap record leaves the hook waiting; after an upgrade,
  restart it:
  ```bash
  amplihack profile auto-switch on
  amplihack profile rotate stop
  amplihack profile rotate start
  ```
- For a session held on the usage-limit menu or in Claude Code's timed wait:
  the session runs inside tmux, so that `$TMUX` and `$TMUX_PANE` are set in
  the hook's environment. The hook types into the session's own pane. Without
  tmux it can only use the wake described below, which does not reliably
  release the menu.

Check that the hook is registered:

```bash
jq '.hooks.StopFailure' ~/.claude/settings.json
```

```json
[
  {
    "matcher": "rate_limit",
    "hooks": [
      {
        "type": "command",
        "command": "/home/you/.local/bin/amplihack-hooks limit-resume",
        "timeout": 608400,
        "asyncRewake": true
      }
    ]
  }
]
```

If this prints `null`, something has stripped the hooks from the file. The
rotator puts them back at the end of its next cycle, and sessions started with
`amplihack claude` receive them through `--settings` in any case. Run
`amplihack doctor` to see which settings files have drifted; see the
[hooks block reference](../reference/hook-block.md).

### What happens on a limit

1. The turn ends with a usage-limit error, and Claude Code runs the hook in
   the background.
2. If no rotator is running, the hook exits at once (`rotator-down`).
3. The hook notes the session's tmux pane from `$TMUX_PANE`, when `$TMUX`
   is also set and the pane id is `%` followed by digits. The pane id is a
   claim made by inherited environment, not evidence, so the hook proves it
   later (step 6). The pane id stays in the hook's memory. When there is no
   such pane, the hook looks for one at step 6: it walks up its ancestry to
   the terminal, runs one read-only `tmux list-panes -a`, and uses the single
   pane on that terminal. It then proves that pane in the same way. A
   named pane that is refused never falls back to this lookup.
4. The hook notes the current swap record,
   `<root>/.auto-switch.d/rotate/swap.json`, or that there is none. It
   starts watching that directory, its own `resume/prompted/` directory and
   the Claude Code process, then reads the swap record once more, so a swap
   made while it was setting up is not missed.
5. It waits. Nothing is read on a timer: the hook sleeps until one of these
   happens:
   - **The rotator writes a new swap record.** The hook checks whether the
     [record qualifies for a wake](#the-swap-record). If the swap is too old,
     the new login is at 100% on either usage window, or it is a marked
     overflow profile that met a limit in the cycle that moved onto it, the
     hook logs `swap-stale` or `swap-no-room` and keeps waiting.
   - **You send a prompt in that session**, for example `continue`. The hook
     ends as `moved-on`. Background task reports and `/usage` are not
     prompts and do not wake it. Claude Code's own automatic continue
     writes the same prompt marker, and when a login change stops it the
     pane is left at `send a prompt to continue`. The marker
     is written when the prompt is submitted, and the hook wakes within
     milliseconds, which can be before Claude Code draws that line. So the
     hook proves the pane, reads the screen once, and keeps waiting while
     the screen shows the stop line or any other usage-limit phrase from
     [the list below](#what-it-looks-for-on-the-screen); otherwise it ends as
     `moved-on` with `detail=limit-screen-gone`. A pane it cannot prove or
     read counts as moved on, with the refusal reason, `no-tmux-pane` or
     `screen-unreadable` as the `detail`.
   - **The session exits.** The hook ends as `session-gone`.
   - **The watched directory goes away**, for example `rotate/` is deleted.
     The hook ends as `watch-lost` and never resumes.
   - **7 days pass**, the longest any usage limit lasts. The hook ends as
     `no-capacity-timeout` and the session stays stopped.
6. Before it resumes, the hook checks again that auto-switch is on
   (otherwise `disabled`) and that you have not sent a prompt (`moved-on`).
   This re-check comes on a swap event, after the prompt event, and is
   stricter: a prompt counts unless the proved pane shows a stop line or
   the spend-limit menu's `What do you want to do?`. The stop lines are
   `send a prompt to continue`, Claude Code's spend-limit line (`You have
   hit your individual spend limit`, or the org's monthly spend limit) and
   its per-model stop lines (`You've hit your Opus limit`, `Sonnet limit`
   or `Fable limit`), which it shows above an empty prompt and waits at.
   Each
   holds only with no conversation turn below it. The spend-limit line
   counts only as its whole sentence, so a reply that mentions a spend
   limit is a turn, not a stop line. Bare usage-limit text does not hold
   the wait here, because it can stay in view above a turn you started,
   but your turn replaces the menu. A spend-limit menu that draws the
   spend-limit sentence above its question is read as the stop line; the
   wait and the keys are the same either way. The menu
   matters when the automatic continue's marker lands before the swap
   record and the stop line is not yet drawn, which a `profile switch` can
   cause, since it writes its record just after the credentials move. It
   reads the screen once, and a prompt that counts is logged as `moved-on`
   with `detail=stop-line-absent` (or the refusal reason, as above).
   Then it proves the pane, once. It walks up its own ancestry to the nearest
   process whose standard input is a terminal, the holder, which can be
   Claude Code or a launcher around it. The pane's `#{pane_tty}`, as tmux
   reports it, must be that terminal, and the holder must hold the
   terminal's foreground process group. A pane inherited from another
   shell, or one that another session owns, is not the terminal of any
   process in the hook's ancestry and fails. For a proved pane it then reads
   the screen once, with `tmux capture-pane -p`, and types nothing unless
   what it read holds one of the phrases in
   [What it looks for on the screen](#what-it-looks-for-on-the-screen). The
   hook then takes exactly one of two paths:
   - **The pane is proved and its screen is one the keys answer.** The hook
     records the resume on disk under its lock, sends Esc, Ctrl+U, `continue`
     and Enter, then exits `0`. Outcome `resumed-keys` records key delivery.
     If a key fails, the hook releases the record, so the next room event
     tries again. Check the session for a reply in
     the original conversation.
   - **There is no keys path.** The hook sends nothing to any terminal,
     records nothing, so the event stays armed for the next room event,
     exits `2` and sends this continue message:
     ```
     amplihack: the login rotator reports a login with capacity. Continue the task you were working on; if the usage limit is still in place, stop and wait.
     ```
     The outcome says why: `not-resumed` with `detail=no-tmux-pane` when no
     pane was named or found, `pane-unverified` when a pane was named or
     found but not proved to be this session's terminal,
     and `screen-unrecognised` when the pane was proved but its screen was
     not one the keys answer. The last of these adds a line of its own before
     the continue message, so the refusal is not left to the log.

The hook chooses one delivery path per wake. The proof shows that the keys
go to this session's own terminal, and the screen check shows that the
terminal is on a prompt they answer. Neither is a parser: the check is a
substring match over the visible screen, so a screen that merely mentions a
usage limit still gets the keys, and a session that had already recovered by
itself can receive one extra `continue` turn, with Ctrl+U clearing any draft
in its input box.

The hook trusts the rotator's reading. It never applies the thresholds
itself and never reads a login or a credentials file. From the transcript
it reads only the time of the last timed entry, which tells it when the session
stopped, and it logs nothing from it.

### The swap record

After each successful swap, and only then, the rotator writes
`<root>/.auto-switch.d/rotate/swap.json` while it still holds its lock:

```json
{
  "seq": 42,
  "live_login": "spare",
  "from_login": "work",
  "swapped_at": 1762654215,
  "reading": { "session": 12, "week": 31, "measured_at": 1762654190 }
}
```

`reading` is the new login's usage as the rotator measured it in that cycle,
rounded up to whole percent. The file holds only login names, numbers, flags
and times. A [`profile switch`](#switch-to-a-login-by-hand) that moves a
login writes one too, with figures from the ledger. A stay, an
ALERT, a refused or failed swap and an in-session auto-switch swap write
nothing. For a plan login, a swap whose target reading was not a
measured reading, or whose session or weekly figure is not a finite number,
writes nothing either, so a missing figure is never recorded as 0%. The
rotator logs `swap record not written: …` and the swap itself stands.

A swap onto a marked overflow profile is always recorded, and the record
adds `overflow`, with the profile's tier and whether the profile met a limit
in the cycle that moved onto it (`spend_block`):

```json
{
  "seq": 43,
  "live_login": "team-credits",
  "from_login": "work",
  "swapped_at": 1762654215,
  "reading": { "session": 0, "week": 100, "measured_at": 1762654190 },
  "overflow": { "tier": 2, "spend_block": false }
}
```

Such a profile is billed per token, and a credit profile in use is often at
100% of its plan week, so its room is whether it met a limit in that cycle,
not its plan figures. A figure the rotator did not read is written as 100.
A hook that does not know this field ignores it and judges the figures,
so it waits on such a record or resumes on figures below 100%, and never
fails on it.

A swap record qualifies for a hook wake when all of these hold.

- `swapped_at` is at or after the stop. The hook uses the last transcript
  entry's time for the stop, or one second before the hook started if that
  is earlier or the transcript time is unavailable.
- `swapped_at` is later than the session's last recorded key resume, if any.
- The record differs from the one the hook first saw, or it qualifies by
  time and `swapped_at` is no later than the hook's start. This allows a swap
  that finished between the stop and the hook's start to wake the session.
- `reading.session` and `reading.week` are both below 100. For a record
  with `overflow`, `overflow.spend_block` is `false` instead, whatever the
  figures.

`reading.measured_at` may be before the stop. The rotator measures before it
swaps, so a session that stops between the two stopped on the login being
swapped away from, and the swap can trigger a wake.

### What it looks for on the screen

Proving the pane says where the keys would land, not whether they answer
what is on it. Before it types anything, the hook reads the pane once with
`tmux capture-pane -p`. Only the visible screen is read, never the
scrollback.

It types the keys when that screen holds any of seven fixed phrases,
matched without regard to case: `what do you want to do?`, `usage limit`,
`continuing automatically`, `session limit`, `5-hour limit`, `weekly
limit` or `send a prompt to continue`, or Claude Code's spend-limit line
or one of its per-model stop lines. The first two match the
usage-limit menu and the timed wait; the next four are the
window names Claude Code prints when a usage limit stops a turn. `send a
prompt to continue` is the line a session is left on when its automatic
continue stops after a login change.

The spend-limit line is matched as a whole sentence, not as the words
`spend limit`, which are common in conversation. With box sides,
whitespace and a leading `●`, `⏺` or `⎿` taken off, the line must open
with `you have hit your` or `you've hit your`, and its first sentence, up
to the first `·`, `. ` or `! `, must end with `spend limit`: `You have hit your
individual spend limit` or `You've hit your org's monthly spend limit ·
…`. A reply such as `● Added a spend limit marker` is not that line, so it
is an ordinary turn.

The per-model stop lines are matched the same way: the first sentence
after the opening must be exactly `opus limit`, `sonnet limit` or `fable
limit` (`You've hit your Opus limit · resets 5pm`). The notice that Claude
Code moved to another model (`Opus limit reached · now using Sonnet`) does
not match. Like `send a prompt to continue`, the spend-limit line and the
per-model lines are stop lines: with no turn below them, the re-check at
the swap keeps the wait and the keys are sent.

For anything else the hook types nothing and takes the exit `2` wake with
outcome `screen-unrecognised`: `detail=screen-unknown` when the screen was
read and matched none of the phrases, `detail=screen-unreadable` when
`tmux` printed nothing or could not be run, and
`detail=account-change-menu` when the screen shows Claude Code's
account-change menu (a line that is `Exit Claude Code` or `Exit and stop
tasks` on its own), whose first option Enter would choose, and
`detail=turn-in-view` when the phrases are all above a conversation turn
(a submitted `> prompt`, a `●` reply line or `esc to interrupt`), so a
person has taken the session on. A stop line still in view above a
person's turn does not hold the pane, so Escape never interrupts it. The wake message names the
refusal. This is what keeps the keys off a permission prompt, a billing
prompt or a shell that has taken the pane's place, where Ctrl+U would clear
a draft and Enter would answer a question nobody asked.

Nothing read from the pane is kept or logged. The match is a substring test,
not a parser, so it can be wrong in both directions: a screen that merely
mentions a usage limit matches, and a future wording that uses none of these
phrases does not. A refused screen leaves the session exactly where the exit
`2` wake leaves it.

### Account moves approved in advance

When a person answers the account-change menu above with `Continue, and
don't ask again`, Claude Code records that pair of logins in
`approvedAccountMoves` in the session's `.claude.json`. amplihack writes
those pairs in advance for every move among the known accounts: every
profile with a recorded account, plan or credit, in any organization, and
every account a config file already names. It writes them into every
Claude config folder the host's sessions use: `~/.claude.json` and each
profile's own `.claude.json`.

The pairs are written after each rotator cycle (the first one at start
among them), at each rotator move, after `amplihack profile login`,
`amplihack profile add` and a `profile switch` that moves a login. A pair
a running session drops when it saves its own copy comes back at the
rotator's next cycle, within one interval (600 seconds by default). Each
folder keeps a backup of its file on each day a pair is added (the seven
newest days are kept; `profile remove` removes a profile's), and the
rotate log gets one line per folder written, with the counts, or why no
pair was added there. A folder that cannot be written does not stop the
others.

It is not established that a session already running reads pairs written
after it started, so expect a standing session to stop at the
menu after a move. The limit-resume hook described above types
nothing on that menu. The `move-resume` hook answers it, within the limits
in [Login-move resume](../reference/profile-command.md#login-move-resume).

It is on by default. To turn it off, set the variable to `0` or `off` in
the shell that starts the rotator and in the one where you run
`profile login`, `profile add` and `profile switch`, then start the
rotator again. `rotate start` passes the
setting to the background rotator as `--approve-account-moves`, and a
launch that autostarts the rotator does the same with the variable it
sees:

```sh
export AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES=off
amplihack profile rotate stop && amplihack profile rotate start
```

`1` or `on` turns it back on. Any other value counts as off and prints one
warning. Turning it off removes no pair already written. The details, including
where the backups go, are in
[Account moves held for Claude Code](../reference/profile-command.md#account-moves-held-for-claude-code).

### The keys it sends

For a session in a tmux pane proved to be its own terminal, and showing a
screen the hook recognised, it sends four inputs in order.

- **Esc** requests dismissal of the limit menu or timed wait.
- **Ctrl+U** clears the input box. Text shown dimmed there is Claude Code's
  predicted next prompt, and Enter would send it.
- **`continue`** is typed as literal text, then **Enter** sends it. If the
  swap carries an organisation-affinity warning, the hook includes it in
  the continuation text.

The hook sends a fixed sequence to the pane it proved for the session. The
sequence excludes digits, `/usage-credits` and `/rate-limit-options`, so no
numbered menu option is ever chosen. The active prompt determines what the
keys do. If a draft, permission prompt or billing prompt has replaced the
usage-limit menu, Ctrl+U can clear a draft and Enter can act on the prompt
that is present.

Each key is a separate `tmux` command, with the pane as its own argument
after `-t`, and the hook waits for each to finish before it sends the next.
Enter is never sent in the same call as the text. If a command fails, or the
session exits part way through, the remaining keys are not sent and the hook
logs `resume-keys-failed` with the number already sent. It does not fall back
to the exit `2` wake. Finish by hand as in
[Continue a session yourself](#continue-a-session-yourself).

Typing `continue` is a prompt, so any other hook waiting for the same
session ends as `moved-on`.

These are the keys a person uses by hand: Esc and `continue` release a session
held on "Usage limit reached · Continuing automatically at …" or on the
`What do you want to do?` menu.
The hook's own run against a live usage limit is not confirmed. What is
tested is the sending: driven against a stand-in `tmux`, a session with
room, a proved pane and a pane showing the menu receives one
`capture-pane` and then exactly these four inputs, for that pane and no
other; a session with no room, no proved pane, or a pane showing anything
else receives none.

An exit `2` wake can leave the usage-limit menu open. The hook sends keys
to dismiss it in a managed terminal. Resuming without terminal input would
require Claude Code to recheck the login and continue the same conversation.

### Verify a wake

When your session hits a usage limit and the rotator swaps to a login with
room, check the hook's outcome and the terminal together.

A session in Claude Code's timed wait ("Usage limit reached · Continuing
automatically at …"), including one with a background agent running, gets the
keys and logs `outcome=resumed-keys`.

- `outcome=resumed-keys keys_sent=4` records that tmux accepted all four
  inputs for the proved pane. No further action is needed unless the reply
  does not appear.
- `outcome=not-resumed detail=no-tmux-pane` records a wake with the continue
  message above, for a session whose pane was neither named by a usable
  `$TMUX_PANE` nor found on its terminal (not in tmux, a malformed pane id,
  or a terminal that matches no single pane). No key was typed and nothing
  was recorded, so the next room event tries again. If the session runs in
  tmux, check that the hook reaches the session's own tmux server.
- `outcome=pane-unverified` records that a pane was named or found but not
  proved to be this session's terminal. `detail=` is one of `bad-pane-id`,
  `no-tty-ancestor`, `walk-limit`, `unreadable-proc`, `tty-mismatch` or
  `not-foreground`. `tty-mismatch` is also logged when `tmux` fails or
  prints nothing. Nothing was typed, and a session held on the menu stays
  there.
- `outcome=screen-unrecognised` records that the pane is this session's
  terminal but what it was showing is not a screen the keys answer
  (`detail=screen-unknown`) or could not be read (`detail=screen-unreadable`).
  Nothing was typed. Look at the terminal: if a usage-limit prompt is still
  there, continue the session by hand.
- `outcome=resume-keys-failed keys_sent=N` records that a key failed or the
  session exited after `N` of the four keys. The record of the event is
  released. A `guard-failed` line before it means the release failed and the
  event stays used.

Every wake outcome leaves the event armed. A `guard-failed` line on its own
before a wake line means the hook could not read the resume state and woke
the session anyway.

A new reply that picks up the prior task in the original conversation
confirms recovery. For `pane-unverified`,
`screen-unrecognised` and `resume-keys-failed`, or if the menu or timed wait
remains, follow
[Continue a session yourself](#continue-a-session-yourself).

### See what it did

Each decision is one line in `<root>/.auto-switch.d/resume/resume.log`:

```bash
tail ~/.claude-profiles/.auto-switch.d/resume/resume.log
```

```
2026-11-09T00:41:07Z resume session=3f9a1c2b7e04 event=7d41e0a9c2b1 outcome=swap-no-room live=work cycle=stayed swap_seq=41 swap_live=third
2026-11-09T00:43:12Z resume session=3f9a1c2b7e04 event=7d41e0a9c2b1 outcome=resumed-keys live=work cycle=stayed swap_seq=42 swap_live=spare pane=5b0e19c4a7d2 keys_sent=4
2026-11-09T00:43:12Z resume session=91be04d2aa70 event=a0c55e1f9d38 outcome=not-resumed live=work cycle=stayed swap_seq=42 swap_live=spare detail=no-tmux-pane
2026-11-09T00:43:12Z resume session=c2d7f0a4e913 event=5e8b36d1f0a7 outcome=pane-unverified live=work cycle=stayed swap_seq=42 swap_live=spare detail=tty-mismatch
2026-11-09T00:43:12Z resume session=4e1c8b07d26a event=b73ad9052f14 outcome=screen-unrecognised live=work cycle=stayed swap_seq=42 swap_live=spare detail=screen-unknown
```

`rotator-down` means the rotator was not running when the limit hit; start
it with `amplihack profile rotate start`. `no-capacity-timeout` means no
swap to a login with room came within 7 days. `moved-on` means you sent a
prompt in that session during the wait, and the pane no longer showed
a stop line (`send a prompt to continue`, the spend-limit line or a
per-model stop line such as `You've hit your Opus limit`); its `detail` names which check decided it
(`limit-screen-gone`, `stop-line-absent`, `screen-unreadable`,
`no-tmux-pane`, or a pane refusal reason). `watch-lost` means the hook could
not watch for swaps; the `detail` field names the reason. `pane-unverified`
means the hook typed nothing; see
[Verify a wake](#verify-a-wake). `pane` is a hash of the pane id, not the
id. The other outcomes are listed in the
[resume log reference](../reference/profile-command.md#resume-log).

### How the hook limits repeated wakes

- **One record per swap.** Only a swap writes `swap.json`. Stays, ALERTs
  and the passing of time leave it alone.
- **Newer than the last key resume.** The hook compares `swapped_at` with
  the session's last recorded key resume before acting on the swap record.
- **Room by a fresh reading.** A swap onto a login at 100% on either window
  logs `swap-no-room` and resumes nothing. A swap onto a marked overflow
  profile is judged on `overflow.spend_block` instead: with `false` it
  resumes, with `true` it logs `swap-no-room`.
  A session stopped by one model's limit, such as the Fable limit, is not
  resumed onto a login the swap record lists in `no_room_models` for that
  model: its week for the model is at or above `--week-at`, or a step's
  record of that model's limit stands. The hook logs `swap-no-room` and waits
  for the next swap.
- **Recorded before the keys, released if they fail.** The hook records the
  key resume under the lock before sending the first key, and releases that
  record if a key fails, so the next room event tries again. A wake (exit `2`)
  records nothing, so a session that was not typed into stays armed.
- **One key resume per limit event.** If a resume is already recorded
  for the same session, error text and login, the hook logs `duplicate`.
  The login is the one the session stopped on. If the rotator swapped away
  from it just before the hook started, use the swap record's `from_login`.
  A limit after a swap to another login is a new event.
- **One key resume per wait.** If another hook records a resume for the
  same session during the wait, the waiting hook logs `duplicate`. The hook
  reads the same two rules again before it wakes the session, and logs
  `duplicate` instead of waking when either applies. If it
  sees a prompt was sent during the wait, and the pane no longer shows
  `send a prompt to continue`, it logs `moved-on`.
- **No count of resumes.** A session is resumed every time a login with
  room follows a limit, however many limits it met that day.
  The two rules above are what prevent a second resume for one event. Each
  log line carries `resumes=<n>`, the session's earlier delivered key
  resumes in 24 hours, as evidence only. A session record that cannot be
  parsed is rewritten and logged as `session-record-reset`; it never stops
  a resume.

If anything it needs cannot be read, watched or written safely, it does not
resume.

### Limits during a wait and after a resume

The hook acts only when Claude Code runs it, on a `StopFailure` event. The
registered matcher is `rate_limit`, and every stop it delivers is treated as
a usage limit, as is any `error` value that is not a known non-limit one.
Every run it gets writes one line to `resume.log`, including `duplicate` and
the early exits `disabled`, `not-limit`, `bad-session-id` and `bad-payload`.
Each line ends with `error=`, the payload's `error` value reduced to
lowercase letters and underscores, so a stop that was refused shows which
value Claude Code sent. A limit stop with no line in `resume.log` is one for
which Claude Code did not run the hook.

Two exceptions, each recorded elsewhere. With auto-switch off, the
`disabled` line is written only when `resume/` already exists, because the
hook creates nothing for a host that never opted in. In that case the call
is recorded by one fixed stderr line with reason `dir_missing`, and no
failure marker is written. When a line cannot be written, one fixed line
goes to stderr on exit `0`. The reason is also saved in
`resume/log-write-failed`, but only when `resume/` exists and is private;
for `dir_missing` and `dir_unprivate` the stderr line is the only record,
and it does not mention the marker. To check a quiet day:

```bash
tail ~/.claude-profiles/.auto-switch.d/resume/resume.log
cat ~/.claude-profiles/.auto-switch.d/resume/log-write-failed
```

- **A limit while a hook for the same session is waiting.** Claude Code
  starts a second hook. No resume is recorded for the event yet, so it waits
  as well. The first to type records a key resume. The other logs
  `duplicate` or `moved-on`.
- **A limit just after a key resume.** The same text stopping the session on
  the same login is the same event, so the hook logs `duplicate`. A stop on
  another login is a new event, and the hook waits for the next swap. The
  login is the one the session stopped on, which is the outgoing one when a
  swap falls between the stop and the hook's start.
- **A stop on one login, then a swap to another.** The swap's record wakes
  the session once, and the log line reads `swap_live=<second login>`. This
  holds when the swap finishes between the stop and the hook's start. If the
  session then hits a limit on the second login, that is a new event and
  the hook waits for the next swap.

### Check automatic continuation at reset

Claude Code's **Continue automatically at usage limit** setting
(`autoContinueAtUsageLimit`) controls whether an open session automatically
waits for its usage limit to reset and then continues. The documented
default is `true`. A swap to another login can still leave the usage-limit
menu open. Claude Code hides the setting in `/config` when managed
settings or `--settings` supply a value. See the
[Claude Code settings reference](https://code.claude.com/docs/en/settings-reference#autocontinueatusagelimit).

Check the user settings file with `jq`. It must contain exactly one JSON
object. If the session uses a custom `CLAUDE_CONFIG_DIR`, use that directory
in the command.

```bash
jq -es '
  if length != 1 then error("settings must contain exactly one JSON object")
  else .[0]
  end
  | if type != "object" then error("settings must be a JSON object")
  elif has("autoContinueAtUsageLimit") and (.autoContinueAtUsageLimit | type != "boolean")
  then error("autoContinueAtUsageLimit must be a boolean")
  else {present: has("autoContinueAtUsageLimit"), value: .autoContinueAtUsageLimit}
  end
' "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/settings.json"
```

For a file without the key, the output is:

```json
{
  "present": false,
  "value": null
}
```

If the key is present with a value of `false`, that file disables the
automatic wait when its value takes precedence. If `jq` reports a parse
error, fix the JSON in the file you inspected. If it reports that the key
must be a boolean, check for a JSON `true` or `false` value. The output
describes that file alone.

For the effective value, check managed settings first, then any JSON or
file supplied with `--settings`, then the user settings file. You can run
the same `jq` query against any settings file you need to check. When none
of those sources sets the key, its presence in the project's
`.claude/settings.json` or `.claude/settings.local.json` disables the
automatic wait. amplihack leaves this key for Claude Code and the user to
manage. See
[Claude Code settings precedence](https://code.claude.com/docs/en/settings#settings-precedence).

Billing type and a server-side flag may affect whether a session waits for
reset or opens the menu, and a reset continuation may request another turn
after a hook wake. Neither has been verified in live sessions.

### Continue a session yourself

This is the fallback for a session the hook could not continue itself. Use
it when `resume.log` shows `pane-unverified` or
`resume-keys-failed`, when the session does not run in tmux and still shows
the usage-limit menu or timed wait, or when the keys were sent and the menu
returned.

The hook types only into its own session's pane. Recovery input for any
other session, including `tmux send-keys` to its pane, is entered by that
session's owner, from that owner's own terminal. Once the active login has
room:

1. If the usage-limit menu or timed wait is still showing, press Esc.
   Some numbered menu options buy usage credits, so do not press a digit.
2. Confirm that Claude Code shows its ordinary input prompt. If you see
   the menu, the timed wait or any other prompt, stop and read what Claude
   Code is asking.
3. Check that the input box is empty. Save any draft you want to keep,
   then clear the input box with Ctrl+U if it contains text or a dimmed
   suggestion.
4. Type `continue` and press Enter.
5. Check for a new reply below the earlier messages in the same conversation.
   Confirm that Claude picks up the previous task. If the menu returns,
   the session is still blocked.

If you send the keys with `tmux send-keys` to your own session's pane
`%5`, send each key in its own call, and send Enter after the text, not with
it:

```bash
tmux send-keys -t %5 Escape
tmux send-keys -t %5 C-u
tmux send-keys -t %5 -l continue
tmux send-keys -t %5 Enter
```

Find the pane id of the pane you are in with `echo "$TMUX_PANE"`.

### Stop other tools that type into panes

Once the hook is registered, stop any script that watches tmux panes and
types "please continue" into them, so that a session is not told to continue
twice.

### Turn it off

`amplihack profile auto-switch off` turns the hook off together with
background rotation and auto-switch. A new limit then exits at once, prints
nothing, and reads only the saved root and the toggle. A hook already
waiting notices at the next swap record and ends as `disabled` without
resuming. To keep rotation but not the resume, delete the `StopFailure`
entry from `~/.claude/settings.json`. `amplihack install` adds it again.

## See how much capacity is left

`amplihack profile usage` ends with a summary across every login. After
the table, it prints:

```
weekly headroom      2.07 login-weeks of 4 (52%)
usable now           2 of 4 logins (session < 95% and weekly < 100%)
next session reset   2026-10-30T18:00:00Z  (night, team: +2 usable)
runway               ~9 h at the last 6 h rate (0.230 login-weeks/h)
resets in next 24 h  2026-10-31T02:00:00Z night +0.85; 2026-10-31T09:00:00Z work +0.30
unknown              2 profiles (no valid reading; excluded from all figures)
```

A login-week is one login's weekly allowance, so `2.07 login-weeks of 4`
means a little over two logins' worth of weekly capacity is left across the
four logins that could be read. Logins that could not be read are counted
as unknown and left out of the figures; they are never counted as empty or
full. The rows above the summary show which they are.

The runway needs about six hours of history. Each rotator cycle and each
`profile usage` run without profile names adds a line to
`<root>/.auto-switch.d/usage-history.jsonl`. Until there is enough it reads
`unknown`. The rate is per hour and uses between four and a half and six
hours of history. It is each login's net rise in weekly use, weighted by
its [capacity weight](../reference/profile-command.md#capacity-weights).
A week is told apart from the next by its reset time, not by a fall in
the figure. A low reading that the next readings reverse, such as a stale
status-line figure, adds nothing. A fall that stays, with the same reset
time, is not use either: later use counts from the lower figure. The runway
also adds back the weekly resets due in the next 24 hours, so when they
make up for the use it reads `beyond 24 h` with the lowest headroom on the
way. It starts from a `profile usage` line, or from a rotator line
from a cycle that skipped none of the logins read now. A
rotator cycle does not probe logins that are running a session, so while
some are busy, run `amplihack profile usage` now and then (every few hours)
to give the runway a starting point.

`amplihack profile rotate status` prints the same figures in one
`capacity:` line from the rotator's last cycle, without probing anything.
It counts every login that cycle covered. A login the cycle read counts
from that reading. A login it skipped because its week is spent until a
stated reset counts with no headroom until then, and the rise it showed
while it was read stays in the rate. Only a week at 100% marks a login
spent. A login whose week is above `--target-week-max` and below 100% is not
spent: it counts with the headroom its kept reading shows, as described
below. A login it did not read for another reason, such as a busy one or one whose
read failed, counts from its newest good reading in the usage history, and
the line says how many logins it counted that way and how old the oldest
such reading is (`2 from older readings (oldest 3h old)`). A login the
cycle did not read because its week is above `--target-week-max` but below
100% counts from the reading the rotator keeps for it, which the cycle's own
line holds with the time it was taken. When that kept reading is older than
any reading counted from an earlier line, the age given is the kept
reading's. When no login was counted from an earlier line, the line gives
the kept reading's age on its own (`oldest reading 2h old`). A login with no
good reading in the history, or only one from a week that has since reset,
counts in `unknown`. When a login counted from an older reading had headroom
then, or the cycle left out a login that counts in `unknown`, that login's
use since is not seen, so the line shows the runway of the newest line that
read every login, with that line's time (`runway ~14 h from the <time>
entry`), or `runway unknown` when there is none in the last six hours. A
`profile usage` line with a failed read is such a line, and gives the runway
of the logins it read.

If your logins are on different plans, give the larger ones more weight in
`<root>/.auto-switch.d/capacity-weights.json`, for example
`{ "team": 2.0 }`, and the summary adds a weighted figure. To count a login
as usable only below a lower session percentage in `profile usage`, set
`AMPLIHACK_PROFILE_USAGE_USABLE_SESSION_PCT=80` or pass
`--usable-session-pct 80`. The `capacity:` line of `rotate status` counts a
login as usable only with the session room the rotator needs for a swap
target: below `--session-at` and at or below `--session-at` minus `--margin`.

For scripts, `amplihack profile usage --summary-json` prints the rows and the
summary as one JSON object. The details are in
[Capacity summary](../reference/profile-command.md#capacity-summary). To
clear the history, delete `usage-history.jsonl` and `usage-history.lock`.

## When no account has capacity

The rotator writes the `ALERT` line only when no login can be moved to: none
has room now, within the rules in [When a swap happens](#when-a-swap-happens).
It then has nowhere to move the login, so it stays put. With an
[overflow profile](#use-usage-credits-when-every-plan-login-is-exhausted)
marked, it moves there instead when the next plan reset is far enough away.

There are two wordings, and they differ in what the rotator knows:

- `ALERT: no profile has capacity` says that every other plan login is known,
  by a fresh reading or a last good one, to have a window at 100% or a spend
  limit, or has a limit handed to the current cycle.
- `ALERT: no capacity known` says that the rotator could not show that, because
  some logins are unknown (a probe was rate-limited or failed), failed, above
  the weekly ceiling, or were not read this cycle.

Both end with the counts of what it found:

```
2026-11-22T00:02:05Z ALERT: no capacity known live=work s=100% w=71% (candidates: 6 unknown (HTTP 429), 3 failed)
2026-11-26T08:00:05Z ALERT: no profile has capacity live=work s=100% w=71% (candidates: 2 hit a limit this cycle, 5 exhausted)
```

The counts appear in this order, and a count of zero is left out: unknown
(with the cause, one entry per cause), not read (a login the cycle skipped before
probing it, with the reason of its `skip:` line), needs sign-in (a login that
cannot be renewed; see [Logins that need sign-in](#logins-that-need-sign-in)), failed, hit a limit this
cycle, exhausted and above the week ceiling. When there is nothing to count, it reads
`candidates: none`. The line never names a login.

If the live login still reads below 100% on both windows, the ledger keeps
the advisory ALERT in `advisory_alert`, leaves `alert` as `null`, and records
the cycle as `stayed`. A `stayed` cycle writes no swap record. The interactive
hook keeps waiting for a [qualifying swap record](#the-swap-record). A waiting
recipe step uses [`last_cycle.live_room`](#steps-that-wait-on-a-usage-limit).
Once the live login reaches 100% or a spend limit, or its probe fails, is
carried or is unknown in that cycle, the ALERT moves to `alert` and the cycle
records `alerted`. See
[Advisory alert](../reference/profile-command.md#rotate-advisory-alert).

A candidate whose probe failed because its login has a problem is never
chosen, and a candidate whose probe was only unknown is chosen only on a last
good reading. Neither stops a swap to another candidate that has room. If every
candidate is counted as failed, the logins are at fault; if they are all
unknown, the probes are: run `amplihack profile usage` to see each profile's
state, or see [When probes fail](#when-probes-fail).

The log is not the only place you hear about it. When a cycle gets as far
as deciding to swap, stay or raise the ALERT, the rotator updates the shared
capacity state from that cycle's measurements, and the status line, Claude
Code, `amplihack claude` and `amplihack recipe run` show a warning such as:

```
⚠ all Claude accounts ≥90% · next reset Oct 22 2am
```

The capacity state uses the auto-switch threshold and exclusion list, not
`--session-at` and `--week-at`, so it agrees with what the status line and
`profile usage` record. The rotator's `ALERT` can therefore appear at
different percentages from the warning. A profile whose probe failed counts
as having capacity, so it does not cause a warning.

The warning needs auto-switch to be on. The rotator rotates with no
auto-switch setting at all, but then it writes only the `ALERT` to its log
and no warning appears. To get the warning as well, run:

```bash
amplihack profile auto-switch on
```

A cycle that stops early, for example on `skip: state lock busy` or
`skip: state changed during measurement (live)`, does not update the
warning; the next full cycle does. The text in brackets names what changed;
see [Rotate revalidation](../reference/profile-command.md#rotate-revalidation).

The warning clears by itself when the first account resets. Where it
appears and how it is deduplicated is in
[When no account has capacity](claude-profiles.md#when-no-account-has-capacity);
the file and the exact rules are in the
[capacity notice reference](../reference/profile-command.md#capacity-notice).

### Logins with room that the rotator stays on

Before the ALERT, the rotator looks for a login to move to under the
[target rule](../reference/profile-command.md#rotate-target-choice). A login
that has room is left only for one with at least `--margin` more room, and,
when the new login is at or above `--session-at`, only once the
[hold](../reference/profile-command.md#rotate-hold) has ended. A login at 98%
of its session has room on paper and almost none in practice, and a swap
onto it from a login with 20 points left would trade one nearly spent login
for another, so it is ranked after every login below `--session-at` and
needs the margin as well.

When the live login has room and no other login has enough more, the rotator
makes no swap and writes one `stay:` line, not an ALERT. Live `login-aa` at
`s=90%,w=80%` has room 10, and `login-ab` at `s=95%,w=60%` has room 5, with the
default `--margin 5`:

```
2026-11-19T20:31:07Z stay: live room 10, best other login has room 5, a move needs 15
```

The rotator stays on `login-aa` and records the cycle as `stayed`. The line
is written once while the situation lasts. Later cycles with the same
readings write nothing more.

When the live login has no room, the margin does not apply. A login at 100%
of its session moves to any login that has room, including one at or above
`--session-at`. After such a move, the ledger's `live_room` is `false` if the
new login is at or above `--session-at`, so a recipe step that is waiting on a
usage limit is not woken by that swap, and wakes on a later cycle that
records room. The wait can last until that login's session window resets,
which may be hours. The rotator moves to such a login only when no login
below `--session-at` qualifies in the organisation group it may move within,
because the ranking puts logins below `--session-at` first. A step woken on a
login at or above `--session-at` would meet its limit at once, so the rotator
does not wake it there. A `profile switch`
still wakes it. Recipe steps waiting on a usage limit read the same test from
the ledger (see [Steps that wait on a usage limit](#steps-that-wait-on-a-usage-limit)).

### Steps that wait on a usage limit

A recipe step that hit a usage limit and is waiting
(see [Waiting for a usage-limit reset](claude-profiles.md#waiting-for-a-usage-limit-reset))
can retry after a rotator swap only if the new login in `~/.claude` has
room. Look for the optional `last_cycle.live_room`
field in `ledger.json`. A live plan login with a valid sign-in and no limit
event records `true` when its session use is below `--session-at` and its week
use is below 100%. A marked overflow login the cycle moved onto or stayed on (a
credit profile or the API-key profile) is the exception: its
`live_room` is `true` unless it met a limit in that cycle, whatever its figures:

```bash
grep -o '"live_room": *[a-z]*' ~/.claude-profiles/.auto-switch.d/rotate/ledger.json
```

```
"live_room": true
```

Four things to know:

- **Stopping the rotator does not wake waiting steps.** `amplihack profile
  rotate stop` records no cycle, and a waiting step wakes only on a cycle that
  has capacity and says room.
- **An older rotator never writes the field.** After upgrading, restart the
  rotator (`amplihack profile rotate stop`, then `amplihack profile rotate
  start`). Until you do, waiting steps sleep to their reset, or end on a
  `profile switch`, instead of waking early on the rotator's swaps.
- **A missing or false `live_room` reads as no room, with one exception.** No
  output from the `grep` means room is unknown. This can happen when a usage
  read fails (for example, HTTP 429), when the cycle takes no reading, or
  with an older rotator. A plan login records `false` when its session is at or
  above the threshold, its week is full, its sign-in ended, or it met a limit
  in this cycle. A limit counts even if the read failed. A move onto marked
  overflow records `true` unless that login met a limit in that cycle. If a
  rotator swap records `live_room: false` or omits the field, the step ends
  its current wait with `end reason=login full` and starts a wait for the new
  login. The recipe log names that login in `account=`.
- **A `profile switch` still wakes a waiting step.** It records the outcome
  `switched` and no `live_room`, which counts as room unless the record states
  `false`. Switching the login by hand is still the way to unstick a step.

The waits and hosts that this rule does not apply to are listed in
[What is not gated](../reference/profile-command.md#what-is-not-gated).
`amplihack profile rotate status` shows the last cycle.

## Use usage credits when every plan login is exhausted

If one of your accounts has usage credits turned on, the rotator can move
work onto it when every plan login is at 100% of its session or week and
the next reset is a long way off, and move work back as soon as a plan login has capacity
or room again. That account is an *overflow profile*. Every other profile is a
*plan profile*.

**Overflow costs real money.** Work on an overflow profile past its plan
limit is billed to the account's usage credits. The rotator keeps that time
short, but it is not a spending cap. The organization spend limit at
<https://claude.ai/settings/usage> is the only hard limit, so set one before
you start.

### Turn on usage credits

Usage credits are an account setting, and amplihack cannot change it. Sign
in to claude.ai as the account, open <https://claude.ai/settings/usage>,
turn on usage credits and set a spend limit. Without this, the account stops
at its plan limit like any other, and the rotator gets nothing from it.

### Mark the profile

The account needs a logged-in profile, as for rotation in general. Mark it:

```bash
amplihack profile overflow add login-aw
```

```
overflow: added login-aw
note: login-aw is used only when no measured plan login is below 100% on both windows and the earliest plan reset is more than --overflow-wait away; work on it is billed to that account.
note: set a spend limit for the organization at https://claude.ai/settings/usage; the rotator is not a spending cap.
```

The mark is stored as `overflow=login-aw` in `<root>/.auto-switch`,
next to the auto-switch exclude list, and not in `config.toml`. The rotator
and auto-switch already read that file on every cycle and every check, so a
running rotator picks the mark up without a restart, and auto-switch skips
the profile from its next check. With several overflow profiles, the rotator
tries them in the order you added them.

`add` and `remove` wait for a running rotator cycle to finish before they
write. If one holds the file for more than 10 seconds, the command changes
nothing and fails with:

```
error: .auto-switch is being changed by another process (the rotator or auto-switch); retry
```

Run it again. A `remove` that printed `overflow: removed <name>` is never
undone by a concurrent write.

Check the marks:

```bash
amplihack profile overflow list
```

```
login-aw
```

A marked name with no profile directory under the root is listed with
`missing` after it, so a typo or a deleted profile shows up here.

Leave the default profile unset. A launch that resolves to a profile
through the default pointer uses that profile directly, whatever the rotator
does. If the default is the overflow profile, every such launch spends
credits; if it is a plan profile, those launches never follow the rotator.
`add` warns when the default names the profile. Clear it with:

```bash
amplihack profile switch --none
```

An excluded profile is never used, even when it is marked as overflow.
`add` warns when the profile is in the exclude list; remove it from the list
with `amplihack profile auto-switch exclude --remove <name>`.

### Choose how long to wait for a reset

The rotator moves onto credits only when the earliest plan reset is more
than `--overflow-wait` seconds away. The default is 1800 (30 minutes). To
wait up to an hour before spending credits:

```bash
amplihack profile rotate stop
amplihack profile rotate start --overflow-wait 3600
```

`AMPLIHACK_ROTATE_OVERFLOW_WAIT` sets the same value. Accepted values are
whole seconds from `0` to `604800` (7 days); anything else is a usage error
that names the flag or the variable. `0` means credits are used as soon as
no measured plan login is below 100% on both windows. The live login still has to
reach `--session-at` or `--week-at` first.

Auto-switch uses the running rotator's wait: `rotate watch` records its
overflow settings when it starts, and every Claude session reads them from
there, so there is nothing to keep in step. Check with
`amplihack profile auto-switch status`, whose `overflow gate:` line shows
the values and says `from the rotator`. Only while no rotator runs does
auto-switch read `AMPLIHACK_ROTATE_OVERFLOW_WAIT` from its own environment.
See [Auto-switch and overflow profiles](../reference/profile-command.md#auto-switch-and-overflow-profiles).

### When no plan reset time is known

A plan profile that reads exhausted without a reset time, or whose probe
read `not_logged_in`, `unparsed` or `spend_limit`, has no known reset.
Unknown resets are left out: one known reset decides the wait. (A plan
profile whose probe timed out, or whose `claude` could not be started or
read, stops the move onto credits for that cycle altogether; see
[When a plan login cannot be measured](#when-a-plan-login-cannot-be-measured).)
When **none** is known, the rotator does not spend money by default: it
writes the no-capacity ALERT and stays on the plan login. To let an unknown
reset move work onto credits at once, opt in:

```bash
amplihack profile rotate stop
amplihack profile rotate start --overflow-unknown-reset 1
```

`AMPLIHACK_ROTATE_OVERFLOW_UNKNOWN_RESET=1` in the environment of
`rotate start` does the same. Auto-switch follows the running rotator's
choice either way. The `overflow: on` log line then reads `next plan reset
unknown`.

### When a plan login cannot be measured

If a plan profile's probe times out, is rate-limited, fails in transport, or
its `claude` cannot be started or read, or its directory is refused just
before the spawn, the rotator cannot tell whether that login has capacity,
so it does not move onto credits in that cycle, however far away the known
resets are. A last good reading does not change that: the login is still
unknown, and it only adds a second reason when it shows room. The rotator
writes the no-capacity ALERT (or makes the free swap onto a plan login that
qualifies) as it would with no overflow profile, and probes again on the next
cycle:

```
2026-10-24T09:00:05Z cycle live=work work:s=97%,w=91% personal:unknown, timeout team:s=100%,w=100%
2026-10-24T09:00:05Z ALERT: no capacity known live=work s=97% w=91% (candidates: 1 unknown (timeout), 1 exhausted)
```

A plan probe that timed out or could not run never moves work onto
credits. If the probes keep timing out, see
[When the host is heavily loaded](#when-the-host-is-heavily-loaded).

A plan profile with no login to use is not in this group either. On Linux,
one with no credentials file is known to have no login, so it shows as
`<name>:failed` but does not hold the move onto credits; see
[Logins with no token](../reference/profile-command.md#logins-with-no-token).
One whose credentials file holds no access token, or an expired access
token and no refresh token, is skipped as `needs sign-in` and is not shown
on the `cycle` line; see [Logins that need sign-in](#logins-that-need-sign-in).

A plan profile whose directory fails the ownership and mode check (it is a
symlink, is not yours, or is open to group or other users) is skipped
before any probe:

```
2026-10-24T09:00:05Z skip: personal (directory refused)
```

Its login cannot be checked, so it might have capacity. The rotator never
chooses it, and does not move onto credits on any cycle until the directory
is fixed. `amplihack profile usage personal` shows `error` with `profile
directory refused`. Run `chmod 700` on the directory (or recreate it if it
is not yours) to bring the profile back into rotation and release the hold.
A directory that changes between that check and the probe reads `error` in
the cycle line instead, and holds credits back in the same way. An excluded
profile is skipped as `excluded` whatever its directory, and an overflow
profile with a refused directory is skipped; neither holds anything back.

A profile that is not logged in, whose `/usage` output cannot be read
(`unparsed`) or that is at its spend limit does not hold credits back: the
login reported that state, and it would otherwise keep the rotator off
credits for good. Such a profile is never chosen; fix it or remove it.

The rule stops only a move from a plan login onto credits. If the overflow
profile you are on hits its spend limit, the rotator still moves to the next
overflow profile, and it moves back to a plan login as soon as one reads
capacity.

A plan login whose probe failed or was rejected does not hold the move when
its newest stored reading shows a window at 100% whose reset, as that
reading states it, is still ahead: it cannot have capacity until then. The
rotator counts it full, and the `per-token` line ends with `; counted full
from a stored reading: <names>`:

```
2026-12-01T04:55:05Z per-token team-credits: no measured plan login below 100%, 0 not measured; earliest reset 2026-12-06T17:00:00Z beyond overflow_wait; marked overflow tier 1; probe ok, no spend limit; counted full from a stored reading: login-b
```

With no stored reading, or one with room, or one whose full window has
already reset, the login still holds the move. See
[A rejected plan login counted full](../reference/profile-command.md#a-rejected-plan-login-counted-full).

Auto-switch does not apply this rule. It decides from the readings it has
recorded, and a probe that timed out or could not run is never recorded.

### Logins that need sign-in

Before it reads a stored login's identity, a cycle checks the login's
`expiresAt` against the current UTC time, both in epoch milliseconds. When
the access token is at or past its expiry, the cycle refreshes it once, in
the same way as a usage read: under the login's `.oauth_refresh.lock` and
within the cycle's identity budget. It then reads the identity once. A
`--dry-run` cycle refreshes nothing, and neither does a cycle for a profile
whose identity it takes from local files only.

A refresh that succeeds is not charged to the identity budget: it is the
refresh the usage read would otherwise make. A refresh that fails, however
long the token server takes, is charged no more than one identity read's
time limit, so a slow or failing token server cannot use up the budget and
leave the logins whose tokens have not expired unread.

A login that cannot be renewed is skipped as `needs sign-in`. That is a
login whose refresh the token server rejects (this includes a login past its
time limit), one with an expired access token and no refresh token, or one
with no access token. The cycle writes one alert for it, which names the
check that failed, with the HTTP status of a rejected refresh, the server's
`error` value and the UTC time of the refusal, and the `expiresAt` its
record shows:

```
2026-12-10T08:00:05Z ALERT: profile personal needs sign-in: identity read: refresh rejected (http 400); error invalid_grant; refused at 2026-12-10T08:00:04Z; expiresAt 2026-12-10T07:12:40Z
2026-12-10T08:00:05Z skip: personal (needs sign-in)
```

A `400` is the server rejecting the grant, which includes a login past its
time limit, or a request it found malformed; a `401` is the server not
accepting the client. A server may also answer a login past its time limit
with `401`; either answer means the login needs sign-in. The renewal is
tried once in each cycle, so a login the server rejected gets one refresh
request and one alert in each `watch` cycle until it is logged in again.
The alert shows no token. Of the server's answer it shows only the status
and the answer's `error` value, at most 64 printable characters; the value is
left out when the answer gives none. An `error` of `invalid_grant` is the
sign of a retired refresh token. A login with no access token keeps the single alert it gets when
its token goes missing. A login that needs sign-in is
counted as `needs sign-in` on the no-capacity line, not as unknown or
failed. It is left off the `cycle` line, as other skipped logins are, and it
does not hold the move onto credits. Log it in again with
`amplihack profile login <name>`.

A login can also stop being signed in outside amplihack: another tool or a
sign-out can replace the login file with one that holds no OAuth tokens.
Each cycle records whether every stored login file holds OAuth tokens, with
its size and modification time. When a file that held them holds none at the
next cycle, in the same place and with no swap since, the cycle writes one
ALERT:

```
2026-12-10T08:10:00Z ALERT: profile personal login changed outside amplihack: the OAuth login was replaced by one without OAuth tokens; changed 2026-12-10T08:04:17Z; size 471 -> 2 bytes; the login needs a new sign-in (amplihack profile login personal)
```

The time is the file's modification time in UTC, and the sizes are those
before and after the change. The ALERT is written once for each change. A
file amplihack wrote, by a refresh, a seed or a swap, never gives it. Log
the profile in again with `amplihack profile login <name>`.

`amplihack profile switch` reads its candidates through the same locked
prelude as a rotate cycle, so a manual switch renews an expired candidate
login in the same way, once and under its lock, and alerts on one that
needs sign-in. A switch onto a login whose renewal succeeds proceeds with
the renewed login; a switch onto one that needs sign-in does not move.

### Rank overflow profiles

Each overflow mark has a tier from 1 to 9 (default 1). Lower tiers are tried
first, so a cheaper kind of overflow comes before a dearer one:

```bash
amplihack profile overflow add login-aw                # tier 1
amplihack profile overflow add team-credits --tier 2   # tried after tier 1
amplihack profile overflow list
```

### What the rotator does

On each cycle:

1. While the live login is a plan profile, the rotator decides as usual,
   by the [target rule](../reference/profile-command.md#rotate-target-choice),
   which includes the
   [plan-room swap](../reference/profile-command.md#rotate-plan-room-swap):
   a move to the plan login that has room, is not above `--target-week-max`
   and ranks first among those that qualify against the live login.
   When there is no such login below `--session-at`, and no measured plan
   login, the live one included, has room with its session below
   `--session-at`, it looks at overflow: if the earliest plan reset is more than `--overflow-wait`
   away, no plan profile's probe was unknown in this cycle (whatever its last
   good reading shows), and an overflow profile can be used, it swaps
   to the first one by tier with `reason=overflow-in` (`reason=limit-event`
   after a limit event in the cycle). A failed live probe
   never leads to credits. A move onto a plan login at or above
   `--session-at` gives way to that move onto a credit profile; it is made
   only when the move onto credits cannot be.
2. While the live login is an overflow profile, it checks every plan
   profile. As soon as one below `--session-at` is eligible, it swaps back,
   to the first-ranked plan login with session room by `--margin`, without
   waiting for `--hold` or needing `--upgrade-margin`. Otherwise it
   stays. A plan login at or above `--session-at` is a way back only off the
   API key, or off a credit profile that cannot spend.

When moving from a credit overflow profile to a plan login, or
from the API key to a plan or credit login, the swap line shows
`reason=limit-event` if this cycle received a limit event for the outgoing
login. Otherwise it shows `reason=overflow-out`.

A plan profile *has capacity* when its probe succeeded and its session and
week use are both below `--session-at` and `--week-at`. It *has room* when
its probe succeeded and both are below 100%. It is a *plan-room target* when
it has room, its week is at or below `--target-week-max`, no limit on it was
handed to the current cycle, and it qualifies against the live login. Credits are billed,
so the rotator never moves onto them while a measured plan profile has room
with its session below `--session-at`, and it moves back as soon as one is a
target below it. [Weekly room above the ceiling](../reference/profile-command.md#weekly-room-above-the-ceiling)
also counts before credits. The named credit fallback ranks last in that
group, including on the way off overflow. A forecast alone never
spends credits: while the live login has room as measured, the host does
not leave it for the fallback's credits. It leaves such a login for the
fallback's plan room only when the plan rules would take the fallback as a
target, and logs `credit fallback <name> taken on its own plan room`. When a
move is due on the measured reading and the live login has no room or cannot
last until the next move, the rotator checks the other plan logins first.
Even if the live rate predicts a full week soon, a stored target gets the
usual confirmation. Check the `reread:` line for the fresh figures and the
`credit fallback` line for the login chosen instead.

Not every plan login is measured. One with a session on it, or leased,
hosting, parked or with no account, is skipped; one whose probe failed gave
no reading. Either may have room. Credits do not wait for a skipped login or
one whose probe read a state such as `not_logged_in`, and the `per-token` line
says how many there were (`2 not measured`). Credits do wait for a probe that
timed out or could not run, and for a plan profile skipped as
`directory refused`: that login might have capacity. The API key waits for
all of these: see [The order the rotator follows](#the-order-the-rotator-follows).

A plan login whose session is at or above `--session-at` has little room
left: a move onto it is soon followed by another. So it does not keep a
credit profile unused. When the live login is at or above the threshold and
no other plan login has session room even above `--target-week-max`,
the rotator can move onto the credit profile rather than
from one nearly full login to the next. It does not move from a login at
100% onto one at 98% while a credit profile can be used. Such a login still
keeps the API key unused, and with no usable credit profile the rotator
moves onto it. See
[Plan logins near their session limit](../reference/profile-command.md#plan-logins-near-their-session-limit).

A credit profile waits until no plan login has room below `--session-at`;
until then the rotator spreads work over the plan-room targets and stays put
when there are none.

An overflow profile's own session and weekly limits show as exhausted in
`profile usage`. That does not stop it being used, by the rotator or by
auto-switch; those are the plan limits the credits cover. Only a spend or
credit limit that a step meets on it, or a call on it that is not accepted,
moves work from one overflow profile to the next, and only for that cycle
(see [the overflow reference](../reference/profile-command.md#rotate-overflow)).

The log shows each move. Auto-switch writes its own moves onto a per-token
profile to the same log, as a `per-token` line that ends `auto-switch from
<profile>`:

```
2026-10-24T09:00:05Z cycle live=work work:s=100%,w=91% personal:s=100%,w=100% login-aw:s=100%,w=100%
2026-10-24T09:00:05Z per-token login-aw: no measured plan login below 100%, 0 not measured; earliest reset 2026-10-24T14:00:00Z beyond overflow_wait; marked overflow tier 1; probe ok, no spend limit
2026-10-24T09:00:05Z swap work->login-aw live s=100% w=91% target s=100% w=100% reason=overflow-in
2026-10-24T09:00:05Z overflow: on login-aw; no measured plan login below 100%, next plan reset 2026-10-24T14:00:00Z
2026-10-24T14:10:05Z swap login-aw->personal live s=100% w=100% target s=0% w=62% reason=overflow-out
2026-10-24T14:10:05Z overflow: off login-aw; back on plan profile personal
```

To see only overflow moves:

```bash
grep -E 'reason=overflow|^\S+ per-token |overflow: (on|off|staying)|spend limit|key_check_refused' ~/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

When the outgoing login has a limit event this cycle, the swap line shows
`reason=limit-event`. For the two overflow moves shown above, the search
still finds the `overflow: on` or `overflow: off` line. For moves onto or off
the API key, also search for `onto API key profile` or `off API key profile`.

### When the only credit login has a session running

This section applies only on a host that cannot make the
[credit link](../reference/profile-command.md#the-credit-link): `~/.claude` and
the profile root on different file systems, or no atomic exchange. Where the
link can be made, a session on a credit login keeps nothing out: the rotator
moves the login into `~/.claude` and leaves a link in its folder, as for any
other move in.

On such a host, a credit login whose folder a running session uses
(`CLAUDE_CONFIG_DIR` set to it) is never swapped into `~/.claude`: the swap would move its login file
out from under that session. The rotator points new launches at it instead
when the cycle's facts say so: the live login has no room, the overflow rule
found no credit login it may take, and exactly one credit login is kept out
only by its running session. That last fact is the overflow rule itself, run
again with that login treated as free: the pointer is written only when the
rule would then move onto it. So the overflow wait (`--overflow-wait`) and
every other overflow rule apply to the pointer exactly as they apply to a
move onto a free credit login. A credit login counts as usable when no limit
on it was handed to the cycle, no call on it was declined in the cycle, it
has no auto-switch hold, and its sign-in has not ended and does not end
inside `--sign-in-end-margin`. The pointer is written only for a credit login
on which a call was accepted in that cycle; a declined call keeps it out for
that cycle, and clears a pointer the rotator holds on it.

The rotator then writes the default pointer naming the credit login, records
that it wrote it in a file beside the pointer (`.default.rotator` in the
profile root, which only the rotator writes), and logs one ALERT line in
place of its usual one. No login file moves, and the live login stays in
`~/.claude`. The record is not kept in the shared rotate ledger, so an older
release that saves that ledger cannot turn the rotator's pointer into a
person's.

With two or more usable credit logins all in use, no pointer is written and
the host stays on the spent login. With a free
credit login, the rotator swaps onto it; that is the overflow rule,
and no pointer is written.

New launches then use the credit login's folder. Recipe steps do too,
although they skip a pointer a person set. The usage-limit wait of any
launch on this pointer, recipe step or interactive `-p` launch, still watches
`~/.claude` rather than the credit login, so the rotator's next move ends the
wait and the retry starts on whatever login the host has then.

A step on `~/.claude` that was already waiting on the spent login when the
rotator wrote the pointer is moved too. Its wait ends `credit pointer` as
soon as the pointer appears, and its retry resolves the launch again, so it
runs on the credit login. A step whose attempt was launched while the
pointer already named that login ran on the credit login itself; a limit met
there is not answered by sending it back to the same login, so its wait goes
on until another event ends it (see
[What ends a wait with no deadline](../reference/usage-limit-waits.md#what-ends-a-wait-with-no-deadline)).

A limit that a launch on the pointer meets is the credit login's: the step
hands it on for the credit login, and its wait's `account=` names it, not
the spent login in `~/.claude`. A session, weekly or spend limit met there
is handed to the next cycle, as it is on a live credit login, and that is
what makes the rotator see that the credit login no longer answers and clear
the pointer (below).

"No room" here means the live login has no fresh reading below 100%: a
reading at 100%, or a limit handed to the cycle. A live login past `--session-at` or `--week-at`
but read fresh below 100% still has room; its ALERT is advisory and the cycle
counts as a stay, so the rotator writes no pointer for it and clears one it
wrote before. A live login whose probe read nothing gets no pointer, as it
gets no move onto a credit login: the overflow rule does not leave a live
login it could not read.

A launch on the rotator's pointer is not pinned to the credit login for what
it starts: `AMPLIHACK_CLAUDE_PROFILE` is not set on its Claude, which instead
gets `AMPLIHACK_CREDIT_POINTER_DIR` naming the folder. A nested
`amplihack claude` or sub-recipe resolves its profile again. While the
pointer is in place it runs on the credit login too; once the rotator has
cleared it, the nested launch drops the inherited `CLAUDE_CONFIG_DIR` and runs
on `~/.claude`. A `CLAUDE_CONFIG_DIR` set any other way is kept: a
launch that inherits one, set by a person or by a pinned launch, inside a
recipe run or not, does not take the rotator's pointer at all, and its
usage-limit wait watches that folder. A `CLAUDE_CONFIG_DIR` naming
`~/.claude` itself is no folder of the launch's own: the launch takes the
pointer, and its wait books a limit on the credit login it ran on.

A launch on the pointer passes the same checks as any profile launch: the
profile-kind check, the auto-switch lease check and the check just before
the spawn. When one of them refuses the credit login, the launch prints one
`warning:` line and runs with no profile, on `~/.claude`, as it would with no
pointer. Its usage-limit wait applies the same checks, so a limit met there
is booked on the login in `~/.claude`.

The arrangement ends at the rotator's next move: a swap, or a cycle that
stays on a live login with room. The rotator then clears the pointer if it
still names that credit login, and clears its record either way. It acts only
when no pointer exists, and never changes or clears a pointer a person set.
A `profile switch` makes the pointer the person's: it writes the pointer and
clears the rotator's record, even when it names the same credit login, so
from then on recipe steps skip it and the rotator leaves it alone.

Nothing else ends it. While no cycle makes a move, the pointer stays and new
launches keep spending credit:

- the rotator is not running (`profile rotate watch` stopped, or no daemon);
- cycles are held by a rotation pin the rotator cannot read (`pin unreadable`);
- cycles stay without a fresh reading of the live login (`stayed-unread`).

A pin set by `profile switch` does not leave it in place, since the switch
itself ended the arrangement. `amplihack profile rotate status` shows the
pointer and, on a `credit pointer:` line, that the rotator wrote it, so a
pointer that ends by itself can be told from a person's. `amplihack profile
switch --none` clears it by hand, together with the rotator's record of it. `--none` does not stop the rotator: if the
case still holds, a running rotator finds no pointer at its next alerting
cycle and writes it again, since a host is not left on a spent login while a
credit login answers. To keep new launches off the credit login, run
`amplihack profile switch <other>` (the rotator never changes a pointer a
person set) or stop the rotator.

It also ends, in the same cycle, when the credit login stops being usable
while the rotator is still alerting: a session, weekly or spend limit a step
met there and handed to the cycle, a call on it that is not accepted, an
auto-switch hold, its sign-in ending, or its
session ending. New launches then go back to `~/.claude`, and the logged
ALERT is the ordinary one again.

The original run ending does not, on its own, end the arrangement. Every
launch through the pointer runs with `CLAUDE_CONFIG_DIR` set to the credit
login's folder, so while any of those launches lives the credit login still
has a session running and is still kept from being swapped in. In practice the
arrangement lasts until a plan login regains room, the live login resets, or
the credit login becomes unusable. `amplihack profile rotate status` shows
the pointer while it is in place.

### See whether you are running on credits

```bash
amplihack profile rotate status
```

```
root: /home/you/.claude-profiles (source: config)
rotate: running
autostart: on (default)
owner: none
pid: 48213
live: login-aw
last cycle: 2026-10-24T09:10:05Z stayed overflow=on
overflow: login-aw
on overflow: yes (login-aw)
log: /home/you/.claude-profiles/.auto-switch.d/rotate/rotate.log
```

`on overflow: yes` needs two things: the login in `~/.claude` is an overflow
profile, and the rotator's last cycle recorded `overflow=in` or
`overflow=on`, meaning it found no plan capacity. If you put the overflow
login in `~/.claude` yourself while a plan login still has capacity, the line
reads `on overflow: no (login-aw is overflow; plan capacity remains)`
until the next cycle moves it out. After `amplihack profile switch
login-aw`, the line reads `on overflow: yes (login-aw, held by
switch)`: the hold keeps you on credits until `amplihack profile switch
--none`. `status` runs no probe.

When the default pointer names an overflow profile, `status` adds a warning
line:

```
default: login-aw (overflow; launches use it directly)
```

`profile usage` marks the profile `overflow` and, when its login is in
`~/.claude` and its own probe in that run shows the session or all-models
weekly limit reached, ends with `running on overflow: login-aw`. A live overflow
login that still has plan capacity is not on credits and gets no footer. While the
rotator is on credits it reports capacity, so the no-capacity warning clears.
When the rotator moves onto it, the
[limit-resume hook](#resume-sessions-stopped-by-a-usage-limit) resumes the
sessions that stopped at a usage limit, and they then run on credits: the
[swap record](#the-swap-record) says the login is a marked overflow profile
that met no limit in the cycle that moved onto it, which counts as room
whatever its plan windows read. A record onto an overflow profile that met
a limit in that cycle is `swap-no-room`, and the hook keeps waiting. Recipe steps in the usage-limit
wait rerun as well, and then run on credits.

### When the credits run out

Claude reports `You've hit your org's monthly spend limit …` (older
versions say `Your organization has reached its monthly spend limit`) when
the credits are used up or turned off. The usage page does not show a
member's spend limit, so the rotator's probe of a credit login never leaves
it out. Two things do, each for one cycle only.

An agent step, the stop hook or `profile note-limit` that meets the spend
limit on the login hands it to the next rotate cycle, with one line:

```
2026-10-24T11:20:05Z ALERT: login login-aw hit its spend limit; handed to the next rotate cycle
```

A running rotator wakes for the hand-off at once. That cycle logs one line,
counts the login as having no room for the cycle, and moves to the next
overflow profile, a plan profile, or nowhere:

```
2026-10-24T11:20:07Z limit: login login-aw hit its spend limit; no room this cycle
```

Before the rotator moves onto a credit login, it makes one short call on
that login, and it moves only when the call is accepted (see
[Entering a credit login](../reference/profile-command.md#entering-a-credit-login)
and [the accepted-call check](../reference/profile-command.md#the-accepted-call-check)).
A call that is not accepted logs one line, and the rotator moves elsewhere
or stays:

```
2026-10-24T11:30:05Z overflow: credit login login-aw not entered this cycle; a call on it was answered with a spend limit
2026-12-03T21:02:14Z overflow: credit login login-c not entered this cycle; a call on it was declined
```

Nothing is stored, so there is nothing to clear. After you raise the spend
limit or add credits, the next cycle whose call on the login is accepted can
move onto it again.

### A limit a step meets

An agent step that meets a session, weekly, spend or credit limit hands it
to the next rotate cycle as a one-time event (see
[the overflow reference](../reference/profile-command.md#rotate-overflow)),
unless the message is about one model's limit, such as the Fable limit, or
it is a session, weekly or credits limit on a credit login (a profile in
the overflow order that is not an API-key profile) that is not live. Then
nothing is handed on, and the step logs one line:

```
2026-12-01T05:07:12Z note: login team-credits week limit not counted (credit login; its own probe decides)
2026-11-30T16:02:40Z note: login login-b hit its Fable limit; no room for Fable until 2026-11-30T17:00:00Z (not blocked)
```

A limit on one model is not handed on as an event, but the step records it
for the login and model, until the stated reset or for at most seven days, or
until a later reading shows that model's week below `--week-at`.
While the record stands, the rotator reads the login as having no room for
that model, as it reads a login whose own week for that model is full, and
the login keeps its room for every other model (see [A limit
on one model](../reference/profile-command.md#a-limit-on-one-model)).

A step that meets a spend limit on a credit login hands it on whether the
login is live or not, because the rotator's probe cannot read a spend limit.
For a step that runs on `~/.claude`, the event names the login that was in
`~/.claude` when the step's attempt started, provided that login was still
live when the limit was met. A running session takes the account moved into
`~/.claude`, so at the limit the step reads the live login and the swap record
again, under the root it read the start login from. When a swap record was
written during the attempt, the live login differs from the one at the start,
or the live login cannot be read, the step hands nothing on and waits as it
would for an unknown login. It logs the same line as when the
step read no live login before the attempt:

```
2026-11-30T14:08:03Z ALERT: login login-a spend limit not handed to the rotator (live login unknown)
```

When the step writes to the running rotator's root, which is not its own,
and that root holds no record of the live login, the step hands nothing on
and prints `amplihack: spend limit not handed to the rotator for any login
(live login unknown)` on its stderr only. It does not use the login recorded
under its own root, which may be stale, and nothing is written to the rotate
log.

The cycle that reads the event logs one line, counts the login as having no
room for that cycle only, and removes the hand-off file:

```
2026-11-30T14:15:37Z limit: login login-c hit its credit limit; no room this cycle
```

Later cycles judge the login on its readings alone: its session and week,
its spend-limit state, its week for each counted model, and a stored window at
100% whose reset is still ahead. A plan login whose reading shows room is a
target again in the next cycle.

An overflow profile needs its usage credits turned on (see
[Turn on usage credits](#turn-on-usage-credits)). With credits off there is
no spend limit to reach: the account stops at its plan limit like a plan
login. If sessions on the overflow profile fail with the spend-limit message
while the rotator stays on it, you have two ways out:

- `amplihack profile overflow remove <name>` makes it a plan profile. A
  spend-limit reading then counts as a failed probe, so the rotator swaps it
  out only after three failed cycles in a row (30 minutes at the default
  interval), and only to a plan profile.
- `amplihack profile rotate stop` stops all swapping and leaves that login
  in `~/.claude` until you start the rotator again.

### Turn overflow off

**Removing the mark does not stop spending.** If the overflow profile's
login is in `~/.claude` and no plan profile qualifies, the rotator
writes a `stay:` line or the no-capacity ALERT and leaves the login there, and
Claude keeps billing work on it to the credits. Stopping the rotator leaves
the login where it is too.

If `rotate status` shows `on overflow: yes`, stop the spending first: turn off
usage credits or lower the spend limit at
<https://claude.ai/settings/usage>. Claude then refuses work on that login,
and while the mark is still there the rotator moves away from it once a
step hands the limit on, as in [When the credits run out](#when-the-credits-run-out).
Ending the Claude sessions on that login also stops spending until the next
launch.

Then remove the mark:

```bash
amplihack profile overflow remove login-aw
```

```
overflow: removed login-aw
```

The next cycle treats the profile as a plan profile again. If its login is
in `~/.claude` at that moment, it is swapped out by the usual rules: because
its plan limits are exhausted, that is a threshold swap whenever another
profile has the margin.

If you move an overflow profile's login into `~/.claude` yourself while a
plan profile has capacity, the rotator moves it back out on the next cycle.
To stay on it, remove the mark or stop the rotator.

### Upgrading and rolling back

Older `amplihack` binaries do not know the overflow settings:

- they count a `.auto-switch` that has an `overflow=` line as corrupt, so
  auto-switch is off for them and the exclude list is ignored;
- they reject a rotate ledger that has overflow fields.

Upgrade every `amplihack` binary that uses the root, including the one the
rotator and the hooks run, and then restart the rotator:

```bash
amplihack profile rotate stop
amplihack profile rotate start
```

To go back to an older binary:

1. Note every marked profile. Run `overflow list` before removing anything:
   ```bash
   amplihack profile overflow list
   ```
2. Make sure the login in `~/.claude` is not on credits. If `rotate status`
   shows `on overflow: yes`, follow
   [Turn overflow off](#turn-overflow-off) first.
3. Remove each mark:
   ```bash
   amplihack profile overflow remove login-aw
   ```
4. Stop the rotator, then run one cycle by hand. With no marks left, the
   cycle records `last_cycle` without the `overflow` field:
   ```bash
   amplihack profile rotate stop
   amplihack profile rotate
   ```
5. Check that nothing is left. `rotate status` must show a `last cycle:`
   line with no `overflow=` suffix and `overflow: -`, and the ledger must
   have no overflow keys:
   ```bash
   amplihack profile rotate status
   grep -c '"overflow"' ~/.claude-profiles/.auto-switch.d/rotate/ledger.json
   ```
   The `grep` prints `0`. If the `last cycle:` line still ends in
   `overflow=`, the cycle was skipped (for example `skip: state lock busy`);
   run `amplihack profile rotate` again.

Then install the older binary and start the rotator.

The exact rules are in the
[overflow reference](../reference/profile-command.md#rotate-overflow).

## Move from the tmux prototype

The rotator refuses to run while the external prototype holds
`<root>/.rotator/lock`:

```
error: the external login rotator holds <root>/.rotator/lock
hint: stop the external rotator (tmux session claude-rotator) first
```

To move over:

1. Stop the prototype: `tmux kill-session -t claude-rotator`.
2. Preview: `amplihack profile rotate --dry-run`. It runs even while the
   prototype is running.
3. Start: `amplihack profile rotate start`.

On its first run the rotator learns which profile is live from the
prototype's `<root>/.rotator/ledger.json`, but only if the profile it names
has no login of its own and, where that profile records an account, the
account matches the one in `~/.claude.json`. Otherwise it writes
`skip: prototype ledger ignored (<reason>)` and finds the live profile by
account, or adopts the login as described below. It only reads that file.
After its first swap it keeps its own ledger, and never creates, writes or
deletes anything under `<root>/.rotator/`. `profile usage` reads both ledgers
and believes whichever was updated more recently.

## Where a login with no profile goes

When trusted evidence establishes that no profile owns the login in
`~/.claude` and no ledger assigns it, the first swap creates
`default-original` (or the next free numbered name) and returns the
outgoing login there. Its display account and any ownership record come
from the trusted outgoing identity. A dry run prints
`would adopt ~/.claude as default-original`.

Adoption requires a complete ownership check. An unreadable login or
ownership record cannot prove that the login is unclaimed. If the check
is incomplete, the command alerts and leaves logins and ledger identity
unchanged. Session JSON cannot authorize adoption or let an empty profile
claim the live login. See [Rotate live profile](../reference/profile-command.md#rotate-live-profile).

## Swap refused

The rotator checks everything before it moves anything. If a check fails it
moves nothing and exits with status 1:

```
error: swap refused: profile work already has a login
hint: nothing was moved; see "Swap refused" in docs/howto/claude-profile-rotation.md
```

| Reason | What to do |
|--------|------------|
| ``profile <name> has no stored login; run `amplihack profile login <name>` first`` | `profile switch <name>` found no login in that profile to move into `~/.claude`. Log it in with `amplihack profile login <name>`, then switch. |
| `profile <name> already has a login` | The profile the live login should return to has a `.credentials.json` of its own. Decide which login to keep; log that profile in again with `amplihack profile login <name>` if needed. |
| `~/.claude and the profile root are on different devices` | Move the profile root onto the same filesystem as your home directory. Logins are only ever renamed, never copied. |
| `a login file is not a private regular file with one link` | The login in `~/.claude` or in the target profile is a symlink, has more than one link, is not owned by you, or can be read by other users. Run `chmod 600` on it, or replace it with a plain file by logging in again. |
| `HOME is not a directory owned by you`, `~/.claude is not a private directory owned by you` | Fix the ownership or mode (`chmod go-w`). |
| `profile root is owned by another user`, `profile root is writable by other users` | Fix the ownership or mode of the profile root (`chmod 700`). |
| `atomic exchange is not supported here` | The system or filesystem cannot swap two files in one step. Only Linux can. Nothing was moved. |
| `Claude holds its refresh lock; the swap waits for the next cycle` | A `claude` session is refreshing its token in `~/.claude` or the target profile. The rotator never breaks that lock; it tries again on the next cycle. If it repeats with no `claude` running, see "Stale refresh lock" under Limits. |
| `~/.claude.json is not a JSON object` | The swap could not record the new account in `~/.claude.json`, so it refuses before anything moves. Repair the file so it holds a JSON object. |
| `the login in ~/.claude is not the account recorded for profile <name>` | The live login would go back to `<name>`, but it is not the account recorded for `<name>`. Saving it there would leave `<name>` holding another account's login. See [The live login is not the profile's account](#the-live-login-is-not-the-profiles-account). |
| `the recorded account could not be written to the .claude.json of profile <name>: <reason>` | The login in `~/.claude` is the account recorded for `<name>`, but `<root>/<name>/.claude.json` names another account and could not be updated. Moving the login there would leave the file naming the wrong account. Repair the file so it holds a JSON object, or check its ownership and mode; the next cycle writes it. |
| `the incoming login is in a different organisation from the live login` | The rotator chose a login in another organisation, but the move was an upgrade, or the live login still has room, has week use below `--week-at`, is not on credits and has not failed its probe. Nothing was moved. The next cycle decides again. If both organisations were unknown, the swap would have gone ahead with the unresolved-affinity warning. |

Three situations write an ALERT instead of refusing:

- `ALERT: no login in ~/.claude; no swap`. The rotator never fills an empty
  `~/.claude`. On a host that never had a login there, move one in with
  `amplihack profile switch <name>`; see
  [First login of a new host](#first-login-of-a-new-host). Otherwise log in
  with plain `claude`.
- `ALERT: the account in ~/.claude is not the one the ledger names (live=work); no swap`.
  The login in `~/.claude` holds the same account as another profile's login. A manual
  `/login` in `~/.claude` replaces whatever login was there; the profile
  that login belonged to is left with no login. The rotator reads again on
  the next cycle, and moves a duplicate copy aside only when no profile is
  left with no login. Otherwise it writes an ALERT with numbered `fix`
  lines, repeated on every cycle until it is resolved. See
  [After a manual /login in ~/.claude](#after-a-manual-login-in-claude).
- `ALERT: auto-switch recovery is inconsistent; no swap`. Run
  `amplihack profile auto-switch repair`.

### The live login is not the profile's account

Both automatic rotation and `profile switch` check the outgoing login,
incoming login, expected ownership records and duplicate claims before
moving a login. They use credential-bound account evidence, including the
organization, and recheck the evidence under the swap locks. A login that
changes during a read must be read again successfully; a normal token
refresh is accepted only after fresh evidence confirms the same account.

Except for [ownership-proven ended-login recovery](#recover-an-ended-live-sign-in),
a required identity read that fails, times out, lacks the fields needed for
the ownership check, or conflicts with a record reports an identity refusal
and moves nothing. It also keeps the existing ledger identity. An unreadable
duplicate candidate is uncertainty, not proof that no duplicate exists.

If a target has no account record and another profile claims its account,
rotation leaves the target in place and tries the next eligible login in
the same cycle. It can use the configured credit fallback when no plan
login has room. Look for `ALERT: trusted login identity: incoming login
is claimed by another profile`. The line names the target and the profiles
that claim the account.

Run `amplihack profile verify` to check the named profiles. Keep the account
in one folder. Use `amplihack profile login <name>` to sign the others in
to their own accounts. A recorded account can still claim the login even
when its folder has no login file. Check the record before removing a
profile. Do not copy login files between folders.

Once rotation saves the refusal, it skips the target and any copies without
an account record, and does not repeat the alert, while the named login files
and account records stay unchanged. A claiming profile with a matching record
can still be chosen, even in the same cycle. Later cycle lines,
`amplihack profile rotate status` and `amplihack profile rotate --dry-run`
show which login rotation skips and why. Changing any of the named files makes
the skipped logins eligible again without a waiting period. A routine token
renewal rewrites a login file, so you can see the alert again for the same
conflict.

For example, if `work`'s login is live while a running session writes
`personal` into `~/.claude.json`, a switch to `spare` still succeeds when
the trusted evidence and records authorize it. `spare` becomes live,
`work`'s login returns to `work`, and the ledger identifies `spare`'s
trusted account. Neither login is moved to rejection storage. A later
session rewrite to `work` does not change that result, including after
10 minutes have passed.

amplihack records the account each profile is meant to hold when you run
`amplihack profile login <name>` and the login is accepted. A swap that
adopts a login into `default-original` records that profile too, and a
swap away from a profile with no record records it when the ledger shows the
outgoing login came from that profile and no other profile holds or has
recorded the same account. The record is
`<root>/.auto-switch.d/expected/<name>.json` and holds the account and its
organization. The same user in another organization counts as another
account, so a `/login` to your personal organization is refused for a
profile recorded with your team organization.

Before a swap moves the login in `~/.claude` back to the live profile, the
rotator compares it with that profile's record. If they differ, the swap is
refused and nothing moves:

```
2026-11-01T09:40:05Z ALERT: swap refused: the login in ~/.claude is not the account recorded for profile work
```

The ALERT is written on every affected cycle until the conflict is fixed.
It names the profile and a redacted reason, never the account or token. `amplihack profile switch` reports the same
refusal and exits 1.

This usually follows a `/login` in `~/.claude` to the wrong account, or a
browser that signed Claude in to whichever account it already had. To fix
it, put the right login back in `~/.claude`:

1. Sign out of claude.ai in the browser, or open a private window.
2. Run plain `claude`, then `/login`, and sign in to the account `work` is
   meant for.
3. Run `amplihack profile rotate` once, or wait for the next cycle. The
   ledger still names `work`, and the new login is the account recorded for
   `work`, so `work` stays live and nothing is logged about it. When a
   swap is due, it now goes ahead instead of being refused, because the
   login in `~/.claude` is the account recorded for `work`. Before
   moving the login into `work`, the swap writes its account into
   `<root>/work/.claude.json`, which still named the account before the
   `/login`, so the next swap back into `work` puts the right account in
   `~/.claude.json`. While the login is still wrong, the one-shot command
   prints the refusal and exits 1. A preview does not reserve the evidence
   or authorize a later swap: the actual attempt validates it again.

`amplihack profile login work` does not help here: `work` is the live
profile, so `login` refuses it before Claude starts.

If `work` is meant to hold a different account, reconcile the ownership
record with that intended account before retrying. Use the supported
[profile login](../reference/profile-command.md#login-check) flow when the
profile is no longer live. Removing a record alone cannot prove ownership
or authorize the next swap.

A missing record may be adopted or backfilled only when trusted evidence
establishes ownership and no other profile claims the account. A record
that exists but cannot be read or trusted blocks the affected operation;
it is not treated as a missing record. Resolve the record's permissions or
contents before retrying. Do not delete a record merely to bypass a conflict.

Supported legacy email-keyed records match under the existing
[record compatibility rules](../reference/profile-command.md#recorded-account).
A UUID is not newly required for every legacy account. A UUID-keyed record
still needs evidence sufficient to match that UUID and organization;
a session's email-only `oauthAccount` neither satisfies nor invalidates it.

## Recovery

A swap is two renames and an update to `~/.claude.json`, recorded in a
journal before the first rename. If the rotator is killed part-way, the next
`rotate`, `start` or cycle attempts recovery before doing anything else.
The recorded inode placement determines whether to finish or undo the
swap; the last recorded step is only a hint. Before further login movement
or ledger settlement, recovery reconstructs fresh trusted login identity
and applicable ownership-record evidence. It only renames logins; it never
deletes or overwrites one.

If required trusted evidence is unavailable, insufficient, changed or
conflicting, recovery retains the unresolved journal, leaves login
placement and ledger identity unchanged, and reports the identity refusal
on each affected attempt. A retry requires fresh authorization; session
JSON cannot supply it.

Recovery safely releases only the refresh locks whose inodes match those
it recorded, including when identity is uncertain or it marks a valid
journal `inconsistent`. A lock with another inode, or one acquired but
never recorded, is left alone. A run with a different `HOME` (under `sudo`
or `cron`) leaves the journal and locks untouched for the correct `HOME`;
an invalid journal cannot authorize cleanup either. See the
[recovery reference](../reference/profile-command.md#rotate-recovery).
After recovery completes, the cycle checks for a
[manual `/login` in `~/.claude`](#after-a-manual-login-in-claude) and
recovers from it where that is safe.

When login placement is inconsistent or a directory fails its safety
check, recovery marks the journal `inconsistent`, writes an ALERT, and
stops swapping until you resolve it:

```
error: rotate state is inconsistent: the login files are not where the journal expects
hint: see the Recovery section of docs/howto/claude-profile-rotation.md
```

Later runs report `an earlier swap stopped half way` in place of the first
reason.

To resolve it by hand, without opening any credentials file:

1. Stop the background process: `amplihack profile rotate stop`.
2. Read the journal, which holds only profile names, phases and inode numbers:
   ```bash
   cat ~/.claude-profiles/.auto-switch.d/rotate/journal.json
   ```
3. List the logins with their inode numbers:
   ```bash
   ls -li ~/.claude/.credentials.json ~/.claude-profiles/*/.credentials.json
   ```
4. Each inode should appear exactly once. Using the journal's `from` and `to`
   profiles and inodes, move each login to where it belongs with `mv -n`.
   Never copy one. `live_ino` is the login that was in `~/.claude` and belongs
   in `from`; `target_ino` belongs in `~/.claude` if the swap went ahead, or
   in `to` if it did not. Claude may have refreshed the login in `~/.claude`,
   so the file there can have an inode that is in neither field. A journal
   whose `link` has the kind `fill` is a move into an empty `~/.claude`: `from`
   and `to` are the same profile, `live_ino` is 0, and only the `target_ino`
   login was being moved.
5. Remove refresh locks the rotator left behind. For each of
   `~/.claude/.oauth_refresh.lock` and `~/.claude-profiles/<to>/.oauth_refresh.lock`,
   compare its inode with the journal's `home_lock_ino` or `to_lock_ino`:
   ```bash
   ls -di ~/.claude/.oauth_refresh.lock
   ```
   If they match, remove it with `rmdir`. If the journal has no inode for a
   lock that exists, and no `claude` is running, it was left by the rotator
   and can also be removed.
6. Delete `journal.json`, then run `amplihack profile rotate --dry-run` and
   check that it reports no pending journal.
7. Start the background process again: `amplihack profile rotate start`.

A `ledger.json` that cannot be read gives the same error. Delete
`<root>/.auto-switch.d/rotate/ledger.json` (`<root>` is the `root:` line of
`amplihack profile rotate status`); the next cycle works out the live profile
again from the accounts.

### After a manual /login in ~/.claude

A manual `/login` in `~/.claude` replaces whatever login was there; the
profile that login belonged to is left with no login. The rotate ledger still
names that profile as live. The rotator finds out whose login `~/.claude`
now holds by asking Anthropic's OAuth profile endpoint, the one Claude
Code's `/status` uses, with the login in `~/.claude` and with each profile's
own login. The server answers with the account each token belongs to, and
the rotator compares those accounts, and the account recorded for the live
profile. It never decides from `~/.claude.json`, which running sessions
rewrite, from `claude auth status`, which reads that file, or from usage
reset times, which accounts created together share.

It does this only when the last swap is at least 10 minutes old
(`SWAP_GRACE`, 600 seconds), and it acts only on two matching readings taken
on separate cycles. The tokens are used in memory only, in the request
header; they are never printed, logged or stored.

If a person moved a profile's login into `~/.claude` and left that profile's
slot empty, the same two-reading rule can correct the ledger without moving
any login. The live account must match exactly one usable profile ownership
record. Its profile directory must pass the safety checks and contain no
login file, including no symlink. Unknown or conflicting ownership records
refuse this correction. Unreadable login files in other profiles do not
block it when their records name other accounts.

After confirmation at least one rotation interval later, the ledger names
that profile as live. The live file and all parked files remain in place.
The previous owner's preserved ended login keeps its file-bound needs-sign-in
state. If that owner's retained ledger identity agrees with its record and
its parked login is tokenless, the correction records that state as well.
This correction creates no last-swap inode proof. It still checks pending
swaps, refresh locks, sessions and leases, and revalidates ownership and the
live file before recording.

The examples below use the root `/home/you/.claude-profiles`, a ledger
naming `login-ay`, and a `/login` in `~/.claude` as the account of
profile `login-aw`, which also has its own login.

#### Right after a swap

For 10 minutes after a swap the rotator skips hand-change recovery,
whatever `~/.claude.json` says. Normal swap authorization still requires
trusted identity evidence. A running
session can still have the outgoing account in `~/.claude.json` minutes
after a swap, so that is not taken as a `/login`. The next cycles carry on:

```
2026-11-03T04:50:10Z swap login-au->login-ah live s=91% w=40% target s=3% w=22% reason=threshold
2026-11-03T04:52:10Z cycle live=login-ah login-ah:s=4%,w=22% login-au:s=91%,w=40%
```

After 10 minutes, the server reports `login-ah`'s account for the login in
`~/.claude`, which is the account recorded for `login-ah`, so nothing
happens then either. Because identity is the server's account, a swap
between two logins whose usage windows reset at the same times also goes
ahead with no note and no ALERT.

#### One profile answers the same

The first cycle that finds `~/.claude` answering as `login-aw` writes a
note and stops without swapping:

```
2026-10-27T03:17:05Z note: ~/.claude holds the same account as profile login-aw (ledger names login-ay); nothing moved, the next cycle reads again
2026-10-27T03:17:05Z ALERT: the account in ~/.claude is not the one the ledger names (live=login-ay); no swap
```

On a later cycle, if the reading is the same, the rotator would keep the copy
in `~/.claude` and move `login-aw`'s copy to a backup. Here it does
not: `login-ay`'s only login was the one the `/login` replaced, and
recording `login-aw` as live would leave `login-ay` with no login
anywhere. The rotator refuses, leaves both logins where they are, and says
what to do:

```
2026-10-27T03:19:05Z ALERT: ~/.claude holds the same account as profile login-aw on two readings (ledger names login-ay), but login-ay has no login of its own, so recording login-aw would leave login-ay with no login anywhere; nothing moved, no swap
2026-10-27T03:19:05Z fix 1: if a /login in ~/.claude replaced login-ay's login: close every claude session that uses ~/.claude, then run: mkdir -m 700 /home/you/.claude-profiles/.rejected-logins/manual-20261027T031905Z && mv -n /home/you/.claude-profiles/login-aw/.credentials.json /home/you/.claude-profiles/.rejected-logins/manual-20261027T031905Z/ && rm /home/you/.claude-profiles/.auto-switch.d/rotate/ledger.json; then run: amplihack profile login login-ay
2026-10-27T03:19:05Z fix 2: if login-ay and login-aw are profiles of one account, run amplihack profile verify to see the account each folder holds, then remove one of the two profiles
```

The server reported one account for both logins, so this is not a
coincidence of reset times. If you ran `/login` in `~/.claude`, follow
`fix 1`. If you did not, the two profiles hold one account: run
`amplihack profile verify` and remove one of them.

`amplihack profile login login-ay` can run straight after `rm`; you do
not need to run a rotate cycle first. With no ledger, it treats `login-ay` as
the live profile only if `~/.claude.json` still names `login-ay`'s
account. If it is refused with `profile 'login-ay' is the rotator's
live profile`, a session rewrote that file before you closed it. Run plain
`claude` without `/login` and quit it, so that it writes the account it
holds; remove the ledger again if a cycle has rewritten it; then run
`amplihack profile login login-ay` again.

The rotator moves a copy itself only when `login-ay` still has its own
login in its folder, so that no profile is left with none. Then the line is:

```
2026-10-27T03:19:05Z recovered: ~/.claude and login-aw held the same account; kept ~/.claude, moved login-aw's copy to /home/you/.claude-profiles/.rejected-logins/rotate-login-aw-20261027T031905Z/.credentials.json; recorded login-aw as live
```

The backup directory is `0700`. If that name is taken, `-2`, `-3` and so on
are added. Backups are never deleted. The profile's `.claude.json` is not
changed.

Before that move, the rotator checks that:

- no `claude` session is running on `login-aw`, and the rotator can
  see running sessions at all;
- Claude is not refreshing its token in `~/.claude` or in `login-aw`;
- auto-switch has not lent `login-aw`'s login to a session, and its
  directory does not host another account's login;
- the profile's login is a private regular file with one link;
- `~/.claude`, the profile and the profile root are on the same filesystem,
  and all of them are private and owned by you;
- no swap journal is pending or inconsistent;
- just before the rename, both logins still read the same and neither file
  has been replaced.

When a check fails, nothing moves and the cycle writes an ALERT and one
`fix` line:

```
2026-10-27T03:19:05Z ALERT: the account in ~/.claude is not the one the ledger names (live=login-ay); profile login-aw holds the same account and has its own login; recovery refused: a claude session is running on login-aw; no swap
2026-10-27T03:19:05Z fix 1: close the claude sessions that use login-aw; the next cycle retries
```

Refusals, with the fix line written for each (`<dir>` is
`/home/you/.claude-profiles/.rejected-logins/manual-20261027T031905Z`):

| `<reason>` | Fix line |
|------------|----------|
| `an earlier swap stopped half way` | `see the Recovery section of docs/howto/claude-profile-rotation.md` |
| `HOME is not a directory owned by you` | `make /home/you owned by you and run: chmod go-w /home/you` |
| `~/.claude is not a private directory owned by you` | `make /home/you/.claude owned by you and run: chmod 700 /home/you/.claude` |
| `profile root is owned by another user`, `profile root is writable by other users` | `make /home/you/.claude-profiles owned by you and run: chmod 700 /home/you/.claude-profiles` |
| `a claude session is running on login-aw` | `close the claude sessions that use login-aw; the next cycle retries` |
| `cannot see running sessions` | `close the claude sessions that use login-aw, then run: mkdir -m 700 <dir> && mv -n /home/you/.claude-profiles/login-aw/.credentials.json <dir>/` |
| `Claude holds its refresh lock` | `wait; the next cycle retries` |
| `login-aw's login is lent out or it hosts another login` | `wait for the auto-switch session to end; the next cycle retries` |
| `a login file is not a private regular file with one link`, `~/.claude and the profile root are on different devices`, `cannot create the backup directory: <error>`, `backup directory is not private: <path>`, `no free backup name` | `move login-aw's copy by hand: mkdir -m 700 <dir> && mv -n /home/you/.claude-profiles/login-aw/.credentials.json <dir>/` |
| `~/.claude changed during recovery` | `none needed; the next cycle retries` |

#### No profile answers the same

A complete trusted scan that finds no duplicate does not by itself prove
which profile owns the live login. The rotator retains the ledger's live
profile and applies the expected-record and ownership checks before any
swap. A credential-bound conflict alerts and moves nothing, even when
`~/.claude.json` still names the expected account.

If the live profile has no ownership record, only the existing adoption
or backfill rules can establish ownership, using trusted login evidence.
Session JSON cannot supply the missing proof. A cycle can also seed the
live profile's record, and when it cannot it names the command to run; see
[Record a profile that shows `no record`](#record-a-profile-that-shows-no-record)
and [Recorded account](../reference/profile-command.md#recorded-account).

A legacy ledger containing only the user UUID cannot prove which
organization owns an unrecorded outgoing login. The ledger
retains sanitized full identity after an authorized swap or confirmed
credential recovery; ordinary observations do not upgrade legacy keys.
An interrupted swap retains both authorized identities in its journal,
so recovery cannot substitute a different unrecorded incoming account or
lose outgoing ownership after the ledger has advanced. Missing legacy
evidence refuses conservatively. The journal also retains preflight lock
ownership before final requests; recovery of `checking` moves no login.

#### When the rotator cannot tell

An unavailable identity endpoint, expired token, incomplete response,
conflicting record, changed login, unreadable duplicate candidate or
exhausted identity-read budget leaves the required evidence uncertain.
The affected operation writes an actionable ALERT on each attempt and
moves no login or ledger identity. The ALERT names the
[cause](../reference/profile-command.md#identity-read-causes):

```
2026-11-05T09:27:02Z ALERT: trusted login identity unavailable: http 429
```

Follow the reported cause: wait for
network or refresh failures to clear, and resolve genuine ownership
conflicts before retrying. Editing session JSON does not resolve them.

An expired login in `~/.claude` is refreshed before any identity read, even
when the ledger is unreadable or the lease view bars the live profile. The
refresh proves nothing about the account. A fresh identity reading normally
authorizes movement; the separate ended-login path requires conclusive
failure plus the ledger ownership and last-swap inode described above. With
an unreadable ledger the cycle then stops, with no move
and no record; see
[Unreadable-ledger stop](../reference/profile-command.md#unreadable-ledger-stop).

An otherwise eligible stored OAuth login still receives the usual usage
read, which can refresh expired credentials. A reading started without
trusted identity cannot select that login. A later cycle must validate
the refreshed credentials and take a new usage reading before a swap.

Recovery from a manual account change still requires two consistent readings
on separate cycles. This is separate from ownership-proven ended-login
recovery, which can activate a target in the detecting cycle.
An uncertain intervening reading cannot count as confirmation: a later
match starts the confirmation sequence again. The 600-second grace and
the protection against moving a profile's only login remain in force.

#### Check which account each folder holds

`amplihack profile verify` asks the OAuth profile endpoint which account the
login in `~/.claude` and in each profile folder belongs to, and compares the
answer with the account recorded for that profile:

```bash
amplihack profile verify
```

```
~/.claude (live login-af) -> user-af@example.com: ok
login-af -> no login
login-an -> no login
login-ao -> user-an@example.com: MISMATCH, recorded for login-an
```

Here `login-ao`'s folder holds `login-an`'s login. To correct a folder, run
`amplihack profile login <name>` with the browser
signed out of claude.ai or in a private window. Do not use the `--fix` flag:
it can move a valid borrowed login out of a profile that a running session
uses. Run `amplihack profile verify` again afterwards; it exits 0 once every
folder holds its recorded account. The full rules are in
[profile verify](../reference/profile-command.md#profile-verify).

`verify` compares accounts, so it cannot tell shared grants apart: two
sign-ins of one account on two hosts show the same account whether or not
they share one refresh grant. The `error` value in a
[needs-sign-in alert](#logins-that-need-sign-in), such as `invalid_grant`, is
the sign of a retired refresh token.

#### Record a profile that shows `no record`

Plain `verify` shows `no record` for a profile the rotator has no recorded
account for. The rotator cannot swap away from a live profile until it has
ownership evidence. If the ledger holds no login identity for it, the
rotator logs:

```
note: no record for live profile login-ax: the ledger has no login identity; nothing moved; run: amplihack profile seed-record login-ax
```

Do this once, in this order:

1. Restart the rotator, so that it runs the installed build:
   `amplihack profile rotate stop`, then `amplihack profile rotate start`.
2. Read the dry run. It must name the live login and report no identity alert:

   ```bash
   amplihack profile rotate --dry-run
   ```

   If it reports `token expired`, wait for the rotator's next cycle, which
   refreshes the live login, and run the dry run again. If it reports `http 429`,
   wait a few minutes and run it again. Other causes are in
   [Identity read causes](../reference/profile-command.md#identity-read-causes).

3. Preview the record. This writes nothing:

   ```bash
   amplihack profile seed-record login-ax
   ```

   ```
   login-ax -> you@example.com, organization 00000000-0000-0000-0000-000000000000: no record; nothing written; run with --write to record it
   ```

4. Check that this is the right account and organization. Then write it:

   ```bash
   amplihack profile seed-record login-ax --write
   ```

If step 3 refuses with
`the ledger's older key is an e-mail, which cannot prove ownership`, this login
cannot be seeded while the ledger names it. Stop the rotator, run
`rm <root>/.auto-switch.d/rotate/ledger.json` and start it again. With no ledger,
the next swap keeps this login under a new `default-original` profile, as
[Rotate live profile](../reference/profile-command.md#rotate-live-profile)
describes. Then run `amplihack profile login <name>` to give `<name>` a login of
its own.

The command moves no login and never overwrites a usable record. Two profiles
that share an e-mail, such as `login-ax` and `login-aw`, are
told apart by account uuid and organization. If they cannot be, the command
refuses, and a rotate cycle's alert names both.

Step 4 matters most for a profile that isn't live: its folder name is the only
link to its login, so a misfiled login could be recorded as correct. To remove a
wrong record, run `rm <root>/.auto-switch.d/expected/<name>.json`. The full rules
are in
[profile seed-record](../reference/profile-command.md#profile-seed-record).

#### Stuck `~/.claude.json`

A missing or stale `oauthAccount` cannot establish ownership or trigger
recovery. The swap constructs display account details from trusted
identity, preserving unrelated JSON fields and the existing file mode.
If the display file cannot be safely read or updated, such as when it is
not a JSON object or its permissions are unsafe, the swap can still
refuse on that file-safety check before moving a login.

Repair the reported file or permission problem and retry. Do not run
`/login` or move a credential solely to repair a display account. See
[Stuck `~/.claude.json`](../reference/profile-command.md#stuck-claudejson).


Some recovery diagnostics speak of the display file. These
messages describe file safety; they never make
session account values proof of login ownership. A stale or missing
`oauthAccount` alone does not trigger recovery. Resolve the actual reported
file problem and trusted-identity refusal before following recovery guidance.
The message grammar is:

```text
ALERT: the account in ~/.claude.json cannot be read (live=<L>); no swap this cycle, the next cycle reads it again; do not /login in ~/.claude, it would replace <L>'s login
ALERT: ~/.claude.json has had no account that can be read for 5 minutes or more (live=<L>): <problem>; no swap until it is fixed; do not /login in ~/.claude before the login there is set aside, it would replace <L>'s login
fix 1: run claude with no CLAUDE_CONFIG_DIR and without /login, then quit it; if <home>/.claude.json then holds an account, the next cycle goes on
fix 2: or give <L> its login back and start over: close every claude session that uses ~/.claude, then run: test ! -e <root>/<L>/.credentials.json && mv -n <home>/.claude/.credentials.json <root>/<L>/ && rm <ledger>; then run claude with no CLAUDE_CONFIG_DIR and /login
```

Guidance can include `it has no oauthAccount block`. That display
condition cannot establish which account the moving credential belongs to.

#### See the current state

`amplihack profile rotate status` shows the current note or ALERT lines:

```
live: login-ay
last cycle: 2026-10-27T03:17:05Z alerted
note: ~/.claude holds the same account as profile login-aw (ledger names login-ay); nothing moved, the next cycle reads again
```

A profile listed in the ledger's `lost_login`, as having lost its login, is
reported on every cycle, and in `status` as a `warning:` line, until
it is logged in again:

```
2026-10-27T03:17:05Z ALERT: profile login-ay has no login anywhere: a manual /login in ~/.claude replaced it. Run: amplihack profile login login-ay
```

The rotator adds no profile to that list, because it refuses any
move that would leave a profile with no login.

While a suspicion like this is open, `amplihack profile switch` refuses. If
the rotator is stopped, run one cycle to settle it:

```bash
amplihack profile rotate
```

To see what the next cycle would do, without moving anything:

```bash
amplihack profile rotate --dry-run
```

It makes the same reads and prints `would recover:`, `would note:` or
`would alert:` with the `fix` lines. A dry run never records a suspicion, so
it reports `would recover:` only when a real cycle has already recorded one
for the same profile.

```
would note: ~/.claude holds the same account as profile login-aw (ledger names login-ay); nothing moved, the next cycle reads again
```

### Go back to an older amplihack

An older amplihack that does not know the
`last_cycle.measured_at` field in `ledger.json` cannot read the file. Its
rotator does not rewrite a ledger it cannot read, so it logs a failed cycle
every interval and never swaps again, and the limit-resume hook waits its
full 7 days for a swap record that does not come.

Rolling back discards the saved identity and installed file details.
If the live profile lacks a recorded account,
[check and record it](#record-a-profile-that-shows-no-record) first.

Before you run the older binary or launch anything with it while
[autostart](#start-the-rotator-automatically) is on:

1. Stop the rotator: `amplihack profile rotate stop`.
2. Delete `<root>/.auto-switch.d/rotate/ledger.json`, where `<root>` is the
   path on the `root:` line of `amplihack profile rotate status`. With no
   root set, it is `~/.amplihack/claude-profiles`, so the file is
   `~/.amplihack/claude-profiles/.auto-switch.d/rotate/ledger.json`.
3. Start the older rotator: `amplihack profile rotate start`.

A ledger written by another build can hold `overflow_blocked` or
`platform_block`. The rotator loads such a ledger, and its next save
omits both.

After an upgrade, `amplihack install` and a one-shot `amplihack profile rotate`
say when a rotator on another binary will switch to the installed build at
its next cycle. If the message calls for a restart, run:

```bash
amplihack profile rotate stop && amplihack profile rotate start
```

Deleting the ledger also clears the swap hold, so the first cycle
may make an upgrade swap sooner than it otherwise would. The same rollback
steps recover an older rotator that is already running and logging failures.

If you cannot tell which login belongs where, log each affected profile in
again with `amplihack profile login <name>`.

## Use an API key as the last resort

An API-key profile runs Claude Code on a Claude Platform API key and is
billed per token. The rotator uses it only after you mark it, only when no
plan login is below 100% on both windows and every
[credit overflow profile](../reference/profile-command.md#rotate-overflow)
has no room or cannot be used, and leaves it as soon as it can. The exact
rules are in the [API-key profiles reference](../reference/profile-command.md#api-key-profiles).

### Set up the profile

Create the profile and log it in to the Claude Platform once:

```bash
amplihack profile add api-key
amplihack profile login api-key   # choose the Claude Platform (API key) option
```

Claude stores the platform credential outside the profile directory, in the
real home directory, and leaves the profile's `.credentials.json` as `{}`.
Check that the profile is detected as an API-key profile:

```
$ amplihack profile kind list
api-key   api-key       (detected: login file has no oauth login)
login-av  subscription  (detected: oauth login)
login-aw  subscription  (detected: oauth login)
login-ay  subscription  (detected: oauth login)
```

A profile with no `.credentials.json` at all shows
`subscription  (detected: no login)` and is refused at launch; it is not
treated as an API key. There is one platform credential per home
directory. A second API-key profile uses the same account and the same
key and is never chosen, so one is enough.

If detection is wrong, set the kind by hand. `auto` returns to detection:

```bash
amplihack profile kind set api-key api-key
amplihack profile kind set api-key auto
```

### Mark the profile

The rotator never uses an API-key profile you have not marked. Mark it to
allow per-token billing:

```bash
amplihack profile overflow add api-key
```

`overflow list` shows `api-key  api-key tier  marked` once it is marked and
`api-key  api-key tier  not marked (not used)` before. An API-key profile is
always tier 10, after every credit tier, so `--tier` is refused for it with
`the API-key tier is fixed at 10`. A kind override or the profile's name does
not mark it. If the profile already has a mark from when it was a credit
account, `kind set <name> api-key` warns you: that mark now allows per-token
billing on the key. Run `overflow remove <name>` if you did not mean that.

Nothing is marked for you, so each host that is to use an API-key profile
needs this command once.

The rotator checks for a key before every move onto the profile, in the
files plain `claude` reads after the move: a non-empty `primaryApiKey` in
`~/.claude.json`, or `ANTHROPIC_API_KEY` under `env` or `apiKeyHelper` in
`~/.claude/settings.json`. The move carries only `.credentials.json`, so a
key in the profile's own files does not pass, and neither does a
`.credentials.json` of `{}`. The check reads those files only: it does not
run the helper or make a request, so it confirms that a key is configured,
not that it works.

A key in those files is used ahead of a plan login while that login is
live: every session on the host bills per token, marked or not, and the
rotator cannot read the live login's usage. `overflow add` warns about it and
the rotator logs `ALERT: home_key`. Leave those files without a key on a host
that bills only plan logins: the rotator then refuses every move onto the
API-key profile. See
[API-key login check](../reference/profile-command.md#api-key-login-check).

### The order the rotator follows

1. Plan (subscription) logins with capacity.
2. Plan logins that pass the target rule but are past a threshold, below
   100% on both windows and with the week at or below `--target-week-max`
   (`reason=plan-room`). Prefer a session below `--session-at`, then the
   sessions that stay below it through the look-ahead on a due swap, then
   the earliest future all-models week end among logins with room, then
   the most room and the lowest weekly use. [The same rounding and unknown end
   rules apply](#when-a-swap-happens). A login at or above `--session-at` is
   a target too, but ranks after every login below it.
3. Plan logins with [weekly room above the ceiling](../reference/profile-command.md#weekly-room-above-the-ceiling),
   with the named credit fallback last on its plan room.
4. Marked credit overflow profiles, tiers 1 to 9, when no plan login has room.
5. The marked API-key profile, tier 10, only with every plan login measured.

The rotator moves onto the API key only when it is marked, every plan login
was measured and is at 100% of its session or week, no credit overflow profile can be used,
the earliest plan reset is further away than `--overflow-wait` and the login
check passes. If the reset is closer, it waits. A failed live probe never
moves work onto the API key, and when every probe fails no reset is known,
so nothing moves unless you set `--overflow-unknown-reset 1`. The log names
the reason before the swap:

```
per-token api-key: no measured plan login below 100%, 0 not measured; earliest reset 2026-11-01T02:14:00Z beyond overflow_wait; marked overflow tier 10; login check passed (primaryApiKey set)
swap login-ai->api-key live s=100% w=61% target s=0% w=0% reason=overflow-in
moved ~/.claude onto API key profile api-key (billed per token)
```

A plan login that was skipped as busy or failed its probe may have room, so
it keeps the key out, and the rotator writes one ALERT naming it:

```
ALERT: API key not used live=login-ai: no measured plan login has room, but these were not measured and may have: login-ac
```

A login in the `amplihack profile auto-switch exclude` list does not count,
so excluding a login that is never available lets the key be used. If `overflow=` marks a profile that was
detected as API-key (no `kind set`, for example a credit account whose login
file lost its OAuth login), the first cycle logs one `warning:` line saying
so, with the command that removes the mark.

If the login check fails, nothing moves, `~/.claude` is unchanged and the
log reads:

```
key_check_refused api-key: no primaryApiKey, ANTHROPIC_API_KEY or apiKeyHelper setting
ALERT: API key profile api-key failed its login check (no primaryApiKey, ANTHROPIC_API_KEY or apiKeyHelper setting); not moving onto it
```

The ALERT is written once, not on every cycle. `--dry-run` prints
`would_refuse api-key: <reason>` in its place.

The full rules are in
[Rotate plan-room swap](../reference/profile-command.md#rotate-plan-room-swap)
and [API-key rotation](../reference/profile-command.md#api-key-rotation).

### Moving back off the API key

While the API key is live, every cycle checks again and ignores `--hold`.
As soon as a plan login has capacity, the rotator moves `~/.claude` to it.
Failing that, it takes the first plan login below 100% on both windows
in the [target ranking](../reference/profile-command.md#ranking). Failing
both, it moves to an available credit profile, which costs less than tokens.

When moving from a credit overflow profile to a plan login, or from the API
key to a plan or credit login, the swap line shows `reason=limit-event` if
this cycle received a limit event for the outgoing login. Otherwise it shows
`reason=overflow-out`. All three moves off the API key log:

```
moved ~/.claude off API key profile api-key to login-av
```

It never moves from a plan login to credits, or to the API key, while a
plan login with a usage reading has room below 100%. A plan login with no
reading may have room, so it keeps auto-switch off the API key too, and
auto-switch writes its own form of the ALERT:

```
ALERT: API key not used session=work: no measured plan login has room, but these were not measured and may have: login-ac; auto-switch from work
```

`session=` names the account of the session that ran out, which is not the
login in `~/.claude`; only the rotator's lines use `live=`. The line goes to
stderr on every exhausted launch and rerun, and to the rotate log once for
each set of unmeasured logins. It is written to the log again when that set
changes, or after every plan login has been measured.

As for the rotator, a profile in the `exclude` list does not count, and
neither does one with no login file or no OAuth login: nothing can measure
it. The rotator's live login counts, though its login file is in
`~/.claude`. Auto-switch cannot measure that login itself: the status line
records only a session's own profile, and `profile usage` probes each
profile's own directory. It uses the rotator's measurement instead: every
cycle, the rotator records in its ledger the logins it measured with no room,
and while that record holds (past the next cycle, at most an hour after the
measurement, and no later than the first reset the rotator read for one of
those logins) those logins no longer keep auto-switch off the key. That includes a login the rotator has
just moved off. When no rotator is running, or the rotator found room on the
live login, the live login keeps the key out until a reading is recorded for
it. To let auto-switch use the key in that state, add the live login to the
`exclude` list.

### See when work is on the API key

```
$ amplihack profile rotate status
...
~/.claude is on API key profile api-key: work is billed per token (since 2026-10-28T14:02:11Z)
...
$ amplihack profile usage api-key
PROFILE         WEEK             W-RESET      SESSION           S-RESET     STATE
api-key (live)  api-key (billed per token)                                  api_key
live: work is running on the API key (billed per token)
times: Europe/London
order: rotator pick (most room in the worse of session and week, then name)
```

`profile usage` runs no `/usage` probe for an API-key profile; there are no
plan limits to show.

### Switch to the API key by hand

`amplihack profile switch api-key` moves the API-key login into `~/.claude`
and pins rotation to it. A pinned API key keeps billing per token even after
plan capacity returns, until you release it:

```bash
amplihack profile switch --none
```

### When the key runs out or is revoked

If an agent step on the API key fails because the credit balance is too
low, the key is invalid or revoked, or the key is rate-limited, the step
hands the error to the next rotate cycle and logs one ALERT:

```
ALERT: login api-key hit its API key exhausted; handed to the next rotate cycle
```

The other kinds read `API key revoked` and `API key rate limited`. When the
step cannot name an API-key profile, it hands nothing on and logs
`ALERT: API key exhausted not handed to the rotator (API-key profile
unknown)`. The cycle that reads the event leaves the API-key profile out for
that cycle only. A cycle whose reading of the API-key profile shows a spend
limit does the same, with one line:

```
limit: API-key profile api-key hit its spend limit; no room this cycle
```

Nothing is stored. Later cycles decide from their own readings and events,
so fund or replace the key at the Claude Platform console; there is nothing
to clear afterwards.

### Launches that would bill the API key by mistake

A subscription profile with no OAuth login of its own has nothing in its
directory for Claude to use, so Claude would fall back to the API key.
`profile run`, `launch --profile`, `claude --profile` and `profile switch`
refuse such a profile and exit 1:

```
error: profile old-team is a subscription profile with no login of its own; launching it would bill the Claude Platform API key per token. Run 'amplihack profile login old-team', or run 'amplihack profile kind set old-team api-key' if per-token billing is intended.
hint: amplihack profile login <name>, or: amplihack profile kind set <name> api-key
```

A profile whose login is live in `~/.claude` is not refused: the launch runs
against `~/.claude`, which holds the login. The rotator likewise refuses any
swap that would leave `~/.claude` with no OAuth login unless the incoming
profile is an API-key profile, and logs
`ALERT: swap refused: <name> has no oauth login and is not an API-key profile`.

## Live default and duplicate logins

While a profile's login is in `~/.claude`, the profile's own directory has
no login. `amplihack profile switch <name>` always leaves it this way: it
moves `<name>`'s login into `~/.claude` and makes `<name>` the default (see
[Switch to a login by hand](#switch-to-a-login-by-hand)). When the default,
or any profile a launch resolves to, is the live profile,
`amplihack claude` runs against `~/.claude` instead of the empty directory
and prints:

```
note: profile 'team' is the rotator's live login, which is in ~/.claude; launching against ~/.claude.
```

The same happens for `--profile team` and for an inherited
`AMPLIHACK_CLAUDE_PROFILE=team`. Without this, Claude would ask you to log
in, and logging in there would put a second copy of an account into
`team`. To stop using a default and let the rotator choose again, run
`amplihack profile switch --none`. See
[Launching the rotator's live profile](claude-profiles.md#launching-the-rotators-live-profile).

`amplihack profile login <name>` refuses a login that duplicates the account
in `~/.claude`, naming the holder as `~/.claude (rotator live profile 'team')`.
`profile usage` and `auto-switch status` warn about a profile that holds the
same account as `~/.claude`. The live profile itself is never flagged against
`~/.claude`. See [Duplicate logins](claude-profiles.md#duplicate-logins).

After a [manual `/login` in `~/.claude`](#after-a-manual-login-in-claude),
the ledger can name a profile whose login is no longer in `~/.claude`.
`profile usage` does not try to tell whose login is there: it marks the
profile the ledger names, as always, and its row shows the numbers of the
login that is actually in `~/.claude`. The duplicate-login warning for
`'~/.claude'` and another profile is printed while both are the same
account. Only the rotator decides whose login `~/.claude` holds, from what
the credential returns; see
[Hand-change notes and alerts](#hand-change-notes-and-alerts).

`amplihack profile login`, the live-profile launch and the duplicate-login
warnings do not change in this state: they still go by the ledger.

Accounts are compared by user and organization: one user in two
organizations is two accounts, and both can be rotation candidates. The
full rule is in
[Which logins count as the same account](claude-profiles.md#which-logins-count-as-the-same-account).

## Limits

- **Linux only in practice.** On macOS Claude keeps logins in the Keychain, so
  there is no `.credentials.json` to move and the rotator writes the
  no-login ALERT; on any system other than Linux a swap is refused with
  `atomic exchange is not supported here`. Hosts without `/proc` cannot tell which profiles have running
  sessions, so every profile counts as in use and none is a candidate;
  `status` reports `unverifiable`. On Windows every `rotate` command is
  refused. On hosts without `/proc`, `profile switch <name>` to any profile
  but the live one is refused, changes nothing, the default included, and
  exits 1. On Windows every `profile switch <name>` is refused the same way:
  it changes nothing, the default included, and exits 1.
  These hosts have no command that sets the default to a profile that is
  not live. A refused `switch` leaves the default alone, because a command
  that reports failure must not change state.
- **Token refresh race.** A `claude` process that refreshes its token during
  the two renames of a swap can write the old account's token into
  `~/.claude`. The rotator swaps only after taking Claude's refresh lock in
  `~/.claude` and in the target profile; if either is already held, it skips
  the swap until the next cycle. This stops a refresh that Claude starts
  during the swap. A `claude` that refreshes without taking the lock can
  still race the swap, which takes two system calls. If a session suddenly
  needs `/login` after a swap, log the affected profile in again. A refresh
  after the exchange is harmless to recovery, which never expects a
  particular file in `~/.claude`.
- **Stale refresh lock.** If the rotator is killed in the instant between
  making Claude's refresh lock and recording it, or between removing the
  record and removing the lock, the lock stays behind and
  `claude` may wait on it. With no `claude` and no rotator running, remove it
  with `rmdir ~/.claude/.oauth_refresh.lock`.
- **Pid reuse.** Before `stop` signals the process it checks the process's
  owner and command line. On Linux the signal goes through a process handle,
  so it cannot reach a new process with the same pid. Elsewhere a short window
  remains between the check and the signal.
- **Sessions keep their login until they reread it.** A running `claude` may
  keep using the outgoing account until it next reads its credentials. A
  session that the hook resumes may therefore stop again at once:

    - If it stops with the same text within about two seconds of the swap, the
      hook logs `duplicate` and does not wait. A later swap does not wake the
      session, and only a prompt continues it.
    - If it stops later, the hook takes that as a stop on the new live login,
      hands it to the rotator and waits for another swap. The rotator then
      treats the new login as out of room, so it may move again although that
      login has room, or write a no-capacity alert when there is no third login.

    In either case, check a resumed session and send it a prompt if it has
    stopped.

- **A hook wake needs a qualifying swap record.** The hook waits up to 7 days
  for a [qualifying swap record](#the-swap-record). If you send a prompt
  during the wait, the hook ends as `moved-on`. If the rotator was down when
  the session hit the limit, the hook already ended as `rotator-down`.
  A session is treated as exited when the hook's parent process exits. If
  Claude Code runs the hook under a shell that outlives it, the hook can
  wait out the 7 days. Claude Code can also
  [continue at reset](#check-automatic-continuation-at-reset) without a swap.
- **Key delivery requires a proved tmux pane.** The hook proves that the pane
  is the terminal of its own Claude Code by
  [walking its ancestry and checking the foreground process group](#what-happens-on-a-limit).
  Without a proved pane it sends nothing and requests a wake by exiting `2`.
  A wake can leave the session on the menu or in the timed wait, and the
  owner then [continues it by hand](#continue-a-session-yourself).
- **Resume is Linux only.** The hook watches for the swap record with
  inotify and for the session's exit with a pidfd (kernel 5.3 or later).
  Elsewhere, or when either cannot be set up, it ends as `watch-lost`.
- **The same user in another organization.** If someone runs `/login` in
  `~/.claude` and signs in to the same user in another organization, that is
  another account: where the live profile has a record, the login does not
  match it and the rotator does not swap it back into the profile. Run
  `amplihack profile usage` to check: the live row then reports the other
  organization's usage, and if another profile already holds that
  organization, both commands warn about a duplicate login.
- **Overflow depends on what `/usage` shows.** The rotator assumes that an
  account on credits still answers `claude -p /usage` after its plan limit,
  and that a used-up spend limit shows there as `spend_limit`. A profile
  marked as overflow is always probed with `/usage`, so it always pays the
  transcript scan. A credit login whose probe fails stays a target, and the
  call made before the move onto it decides.
- **The warning can say exhausted while on credits.** The status line and
  `profile usage` do not know about credits and may record the no-capacity
  warning between cycles; the rotator's next cycle clears it.
- **A manual `/login` in `~/.claude` loses a login.** A manual `/login` in
  `~/.claude` replaces whatever login was there; the profile that login
  belonged to is left with no login. The rotator recovers the rest by itself
  only when exactly one profile has the new account; it never restores the
  lost login and never changes what `/login` does. Log that profile in again
  with `amplihack profile login <name>`. Backups under
  `<root>/.rejected-logins/rotate-…` are never pruned; delete them yourself
  once you no longer need them.
  A manual `/login` onto an overflow profile's account is recovered the same
  way, and the same cycle then moves off it whenever a plan login has
  capacity, so a `/login` by hand never leaves work running on credits.
- **A rotator that does not know the hold ignores `switch`.** The hold from
  `profile switch` is a file the rotator reads on each cycle. A running
  `rotate watch` that has not recorded at start-up that it honours the hold
  may swap away, and `switch` prints a warning when it finds one. Restart it
  then: `amplihack profile rotate stop`, then `amplihack profile rotate start`.
- **No early resume during a hold.** The limit-resume hook does not resume
  sessions while a `switch` hold is in force, because held cycles write no
  swap record, and the usage-limit wait reruns
  a step only when its limit resets; see
  [What the hold changes](#what-the-hold-changes).
- **Each cycle starts `claude` once or twice per profile.** Each probe
  starts `claude` for the `get_usage` request, and again for `/usage` when
  that request falls back, a few profiles at a time. A short `--interval`
  means many processes.
- **`get_usage` is experimental in Claude Code.** A Claude Code update can
  change or remove it. amplihack then falls back to `/usage` on every probe,
  which is slower but still correct. When Claude's own usage lookup fails,
  it can answer `get_usage` with figures it stored earlier, without marking
  them as old; compare with `AMPLIHACK_PROFILE_USAGE_PROBE=text` as in
  [Compare the two probe methods](claude-profiles.md#compare-the-two-probe-methods).
