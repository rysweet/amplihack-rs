### Each login's sign-in end time is shown, and the rotator acts before it

#### Added

- `amplihack profile usage` and `amplihack profile rotate status` show each
  profile's Claude sign-in end time in UTC, or `unknown` when it cannot be
  read. `--json` gives it as `sign_in_ends`. The rotator reads the time from
  `claude auth status`, at most once for each change of the profile's login
  file, and keeps it in `.auto-switch.d/rotate/sign-in-end.json`. A read
  that fails (`claude` not found, a command not built, a non-zero exit, a
  timeout or output with no `loginExpiresAt`) is kept as `unknown` with its
  cause, logged once, and not read again by any cycle: there is no timer,
  poll or retry. Both views show the cause as `unknown (<cause>)`, and
  `--json` gives it as `sign_in_end_cause`. The two views read that file
  and start no `claude`, so a time the rotator has not read since the login
  file last changed shows `unknown`. The stored login has no field for it.
- `amplihack profile usage --sign-in-ends` runs `claude auth status` for
  each login with no cache entry for its login file, and once more for each
  login whose kept result has no end time, as many at once as the probes,
  and keeps the result for both views: the way to read the times on a host
  with no rotator running, and to retry a failed read.
- `amplihack profile rotate --sign-in-end-margin DURATION` (default `2h`,
  `0` off): a login within the margin of its end is no target, and a live
  login within it makes a swap due with `reason=sign-in-end`, whatever the
  hold. The target needs session room under rule 1 of #1906 (a session at
  or below `--session-at` minus `--margin`), and may have less room than
  the live login. With no such target the rotator stays.
- `amplihack profile rotate --sign-in-end-alert-days N` (default `3`): one
  ALERT for each login and end time when the end comes within N days, and
  one more when it comes within the margin. The ledger records each. This
  covers every stored login that is not excluded, including one in use by a
  session, leased or parked, and every login while the rotator is pinned.
- No `claude` runs for the time while the rotate state lock is held: the
  cycle reads the cache under the lock and runs `claude auth status` once
  it has released it, before it measures. A login already read adds no
  wait. The first read after a change runs as many at once as the probes
  (2 to 4 by default, `AMPLIHACK_PROFILE_USAGE_PARALLEL`), each within the
  probe timeout (120 s): 48 logins with no cached time delay that cycle by
  up to 24 to 48 minutes. The cache survives a restart. A cache that cannot
  be written is logged once for each read as `sign-in end cache not
  written: <path>: <error>`, since every later cycle then reads each login
  again; a store that cannot be listed drops no cache entry. The ALERTs
  come from the times read under the lock in step 6.
- A `sign_in_end_alerts` ledger entry the rotator cannot use is dropped and
  logged once, and the rest of the ledger still loads.
- An end time that cannot be read changes no choice and writes no ALERT
  ([#3750](https://github.com/rysweet/amplihack-rs/issues/3750)).
