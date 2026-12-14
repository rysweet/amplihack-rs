### A swap target's figure comes from a read made for the swap

#### Fixed

- A rotator could swap onto a login on a stored reading after another host
  had spent that login. The live login was at its threshold, so the swap was
  due. The target's read in the cycle, or its confirming read, answered 429
  or failed, and the due-swap exception of #2820, #3691, #3707, #3724 and
  #3725 then took the target on the stored figure the decision had ranked
  on. The confirming read was made. Its failure was overridden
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
  stays on its current login. No timer or retry is added, and there is
  still at most one confirming read per decision.
- The swap line no longer carries the ` unconfirmed (...)` suffix. A last
  good reading still ranks candidates whose probe failed (#2910, #3734), and
  a credit login's entry call still decides a move onto it (#3627, #3778).
- The watch cycle no longer confirms a plan login whose read in the cycle
  failed on the reading it kept after the login's windows' resets, and no
  longer makes a test call on such a login when it is the move target
  (#3728, points 5 and 6). The confirmation rejects that target without a
  read, so the call's answer could not change the swap, and an accepted
  call used to end the cycle's reads early. The `overflow:` and `per-token`
  lines no longer append `test call accepted` or `test call not accepted`.
- Reversed behaviour: after a 429, an accepted test call (#3728) no longer
  lets the rotator leave an overflow login on a last good reading, and after
  the confirming read rejects the preferred target the rotator stays rather
  than taking the next one on its stored figure (#3808).
