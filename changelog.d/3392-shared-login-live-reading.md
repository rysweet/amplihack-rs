### The rotator sees a shared login run out, and a limit stop moves it at once

#### Fixed

- The rotator reads its live login from the usage endpoint in every cycle,
  in `profile rotate`, its `--dry-run` and every watch cycle, and never from
  a stored reading. A stored reading is the server's figure when it was
  taken, up to 300 seconds earlier, so a login that another host also used
  in that time looked further from its limit than it was. Sessions on both
  hosts stopped at the limit before either rotator moved. A saved 429 retry
  deadline still declines the read with nothing sent. Candidates and
  `profile usage` keep their stored readings, except that no reader gives
  the live row a login's kept usage-endpoint reading (#3726): the live row
  of `profile usage` is read from the endpoint too.
- The `limit-resume` hook now hands a usage-limit stop on the live login of
  a `~/.claude` session to the rotator, through the hidden
  `amplihack profile note-limit` command. The stop is recorded as a recipe
  step's limit is, so the rotator moves at once instead of at its next
  reading, and the hook then continues the session in its pane. The hook
  starts the command and does not wait for it. A command that cannot be
  started is logged as `limit-note-failed` (`detail=note-not-started`) and
  the wait goes on. The command logs its own outcome in the rotate log,
  including a stop text it does not recognise (exit 3); with no rotate
  ledger it records nothing and writes no rotate log (exit 4).
