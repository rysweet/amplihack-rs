### A swap target's figure comes from a read made for the swap

#### Fixed

- A rotator could swap onto a login on a stored reading after another host
  had spent that login. The live login was at its threshold below 100%, so
  the swap was due and the live login could still run. The cause was found from the code alone; the host's rotate log was
  not read. Two cases lead there, and this change closes both. In the first,
  the target's read in the cycle answered 429 or failed, and the due-swap
  exception of #2820, #3691, #3707, #3724 and #3725 took the target on the
  stored figure the decision had ranked on before any confirming read was
  made. In the second, the confirming read was made and answered 429 or
  failed, and the same exception overrode that failure
  ([#3848](https://github.com/rysweet/amplihack-rs/issues/3848)).
- A swap target is now taken only on a successful read made in the cycle
  that makes the swap. In a one-shot `rotate` that is a confirming read
  made for the target. In a watch cycle, a successful read by the cycle's
  walk confirms the target, as before (#3728). A stored reading never
  confirms a target, including a walk read that the usage source answered
  with a passive or cached reading (#3859); the gate then makes the
  confirming read with the cache turned off. A target whose read in the
  cycle failed is rejected without a read, and that rejection leaves the
  decision's one confirming read for the next candidate selected. A target
  whose confirming read answers 429 or fails is rejected, and the rotator
  then moves to a candidate already confirmed by a read in the cycle, or
  stays on its current login, while the live login can still run. No timer
  or retry is added, and there is still at most one confirming read per
  decision.
- A live login that cannot run (a plan login with a standing block, or a
  window at 100%) keeps the rule of #2820, because a stay there is a
  certain stop. When no candidate is confirmed and a candidate's read
  failed, answered 429 or ran out of time, or was left unread at the one
  confirmation, the rotator moves onto the first such candidate on the
  recent reading the decision used, with its per-model weeks known. The
  swap line ends with ` unconfirmed (...)`. The swap record is written from
  the reading that line shows, as on main (#3702, #3728), and the capacity
  file, the no-room marks and the live room record that login as read
  nothing. This move comes before the credit fallback (#3873),
  which applies only when there is no candidate at all. A last good reading
  still ranks candidates whose probe failed (#2910, #3734), and a credit
  login's entry call still decides a move onto it (#3627, #3778).
- The watch cycle no longer confirms a plan login whose read in the cycle
  failed on the reading it kept after the login's windows' resets, and no
  longer makes a test call on such a login when it is the move target
  (#3728, points 5 and 6). The confirmation rejects that target without a
  read, so the call's answer could not change the swap, and an accepted
  call used to end the cycle's reads early. The `overflow:` and `per-token`
  lines no longer append `test call accepted` or `test call not accepted`.
- The cap of three re-reads per cycle is removed, with its
  `reread: <name> limit reached; treated as unknown` line and the
  `<N> not tried (re-read limit 3)` count of the no-target ALERT. A
  rejection without a read no longer counts as a read, and the one
  confirming read per decision ends the gate's reads, so the cap could not
  be reached.
- Reversed behaviour: after a 429, an accepted test call (#3728) no longer
  lets the rotator leave an overflow login on a last good reading, and,
  while the live login can still run, after the confirming read rejects the
  preferred target the rotator stays rather than taking the next one on its
  stored figure (#3808).
