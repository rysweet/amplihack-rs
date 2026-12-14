### A swap target's figure comes from a read made for the swap

#### Fixed

- A rotator could swap onto a login on a stored reading after another host
  had spent that login. The live login was at its threshold, so the swap was
  due. The target's read in the cycle, or its confirming read, answered 429
  or failed, and the due-swap exception of #2820, #3691, #3707, #3724 and
  #3725 then took the target on the stored figure the decision had ranked
  on. The confirming read was made. Its failure was overridden
  ([#3848](https://github.com/rysweet/amplihack-rs/issues/3848)).
- A swap target is now taken only on a successful confirming read made
  for it in the cycle that makes the swap. A successful probe of the cycle
  ranks a candidate but does not confirm it. A target whose read in the
  cycle failed is rejected without a read, and that rejection leaves the
  decision's one confirming read for the next candidate selected. A target
  whose confirming read answers 429 or fails is rejected, and the rotator
  then moves to a candidate already confirmed by a read in the cycle, or
  stays on its current login. No timer or retry is added, and there is
  still at most one confirming read per decision.
- The swap line no longer carries the ` unconfirmed (...)` suffix. A last
  good reading still ranks candidates whose probe failed (#2910, #3734), and
  a credit login's entry call still decides a move onto it (#3627, #3778).
- Reversed behaviour: after a 429, an accepted test call (#3728) no longer
  lets the rotator leave an overflow login on a last good reading, and after
  the confirming read rejects the preferred target the rotator stays rather
  than taking the next one on its stored figure (#3808).
