### Login-event, rotator and goal-loop tests no longer depend on host load

Fixes [#3914](https://github.com/rysweet/amplihack-rs/issues/3914).

#### Fixed

- A usage-limit wait on a login folder that did not exist yet now moves to
  that folder when it appears, including when it appears while the watch is
  being set up. Before, the wait could miss the later write to the login
  file.
- The login-event tests queue their file events before the wait runs and no
  longer decide their result with a receive timeout.
- The rotator daemon test drives the rotator one cycle at a time through a
  test-only step pipe, armed only under the test home guard. A rotator told
  to be stepped that cannot arm its pipes logs why and exits, so the test
  fails with evidence instead of waiting with no bound.
- `amplihack recipe run` waits for its runner's capability answer until the
  run is stopped (a signal, or its parent's exit), not for ten seconds. On a
  heavily loaded host a goal loop's turn run passed that limit and failed
  before any step, so the loop wrote no decision for that turn and ran
  another; this is why the merge-authority goal-loop test found no turn-001
  decision. A run stopped while it waits for the answer ends with the
  signal's status. The start-up freshness check keeps its ten-second limit.
- The rotate test of a switch release with a free lock no longer needs the
  switch and the release to fall in the same second. Both write the
  `switch_reread` mark at their own second, so the test now allows that mark
  to move forward and checks that nothing else in the ledger changes.

#### Changed

- The merge-authority goal-loop tests report every turn's records when a
  drive writes no turn decision.
