### The rotator sees a shared login run out, and a limit stop moves it at once

#### Fixed

- The rotator reads its live login from the usage endpoint in every cycle,
  in `profile rotate`, its `--dry-run` and every watch cycle, and never from
  a stored reading. A stored reading is the server's figure when it was
  taken, up to 300 seconds earlier, so a login that another host also used
  in that time looked further from its limit than it was. Sessions on both
  hosts stopped at the limit before either rotator moved. A saved 429 retry
  deadline still declines the read with nothing sent. Candidates and
  `profile usage` keep their stored readings.
- The `limit-resume` hook now hands a usage-limit stop on the live login of
  a `~/.claude` session to the rotator, through the hidden
  `amplihack profile note-limit` command. The stop is recorded as a recipe
  step's limit is, so the rotator moves at once instead of at its next
  reading, and the hook then continues the session in its pane. A failed
  hand-off is logged as `limit-note-failed` and the wait goes on. The hook
  waits for the command at most 30 seconds and then kills it
  (`detail=note-timed-out`). A
  hand-off that records nothing, because the command does not recognise
  the stop text (`detail=note-unrecognised`, exit 3) or finds no rotate
  ledger (`detail=note-no-ledger`, exit 4), is logged the same way rather
  than passing as success.
