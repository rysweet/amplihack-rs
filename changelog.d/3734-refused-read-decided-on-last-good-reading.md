### Decide a candidate whose usage read answers HTTP 429 on its last good reading, and read a credit login's /usage spend

#### Fixed

- A candidate whose usage read answered HTTP 429 is judged as a swap target
  on the reading the decision used, its last good reading. The data checks
  of the due-swap rule still apply: the reading is at most five hours old
  and later than the login's last departure, its per-model weeks are known
  with none at or above `--week-at`, and it shows no more use than the live
  login. On a due swap it is taken on that reading. On a swap that is not
  due, one test call is made on it first, and it is taken only when that
  call is accepted. After a call that is not accepted the cycle stays,
  whether the target's own read answered 429 or it was not read again after
  another login's 429. The same holds for a read held under the login's saved retry
  deadline after an earlier 429. Before, a swap that was not due rejected
  such a target with `reading unknown (HTTP 429)` and work stayed on overflow
  logins while plan logins had room. The live login is never decided on a
  last good reading.
- Once a usage read of a cycle answers HTTP 429, the cycle makes no further
  usage read: no target confirmation, no read of a credit login before a move
  onto it, and no read of a plan login whose stored reset has passed. A target
  it would have read is taken on the reading it holds under the same checks
  and the same test call, or is unknown for the cycle. While the live login
  can still run, the cycle enters no credit login it did not read, whether it
  holds a kept reading of it or none, and whether or not the login's own read
  was the one that answered 429: it stays, and a later cycle that can read
  the login makes the move. A login the cycle read counts as read even when
  the read showed no figures. A live login whose sign-in has ended, or that
  is excluded, cannot still run. Otherwise a live credit login can still run
  unless it is blocked, since a full session or week window does not stop a
  credit login; a live plan login can still run unless it is blocked or its
  session or all-models week is at 100%. One model's week at 100% does not
  stop a live plan login, and nor does a read of it that failed. When the live login cannot still run, the move
  stands on the kept reading, its entry call decides, and the swap line marks
  the target unconfirmed. Such a stay records the cycle as a stay on credits
  when the live login is a credit login, and as no overflow move otherwise.
  The next cycle reads as usual. The one read
  still made is the live step's re-read of a stale live reading, since the
  live login is never decided on a last good reading; whether a 429 should
  stop it too is left open on #3734.
- A last good reading taken before the login's session window reset, by
  the reset time in the login's stored reading, no longer stands for the
  login. Before, a candidate whose read answered HTTP 429 was judged on such
  a reading, at 96% or 100% of a session that had already reset, and the
  rotator reported `no target has session room` and stayed on a login at
  100% of its week. Such a candidate is now unknown for the cycle and is
  read in the next one.
- While any plan login the rotator may move to has a room that is not known
  for the cycle, the session-room stay line reads `no known target has
  session room ..., <K> unknown` in place of `no target has session room`,
  whatever the other candidates read. Before, one candidate known at 96% of
  its session was enough for the line to claim no target had room while
  another went unread.
  The qualified line has its own ALERT key kind,
  `no-capacity/session-room-unknown`, so a stay that turns from every login
  known to some unknown (a session reset on a login whose read answers 429),
  or back, writes the new line rather than keeping the earlier one.
- The swap line of a target taken on its last good reading names when that
  reading was taken, as a UTC minute.
- The `/usage` text of a login marked as overflow, when it has an `Extra
  usage` spend section and no session or week line, now reads as `ok`, or
  `spend_limit` when the spend figure shows the limit reached, with no
  session or week figure. A login not marked as overflow is never read this
  way, so a plan reading that lost its usage lines stays `unparsed`. The
  spend-section form has not been checked against a captured credit login's
  output; #3865 holds that check, and #3847 stays open until it is done
  (refs #3847, follow-up #3865).
