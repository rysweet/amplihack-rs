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
- A goal loop's turn run no longer fails before its first step because a
  heavily loaded host took more than ten seconds to answer the runner's
  capability check. The loop then wrote no decision for that turn and ran
  another; this is why the merge-authority goal-loop test found no turn-001
  decision. This holds for Claude and for Codex runs. See "Changed".
- The rotate test of a switch release with a free lock no longer needs the
  switch and the release to fall in the same second. Both write the
  `switch_reread` mark at their own second, so the test now allows that mark
  to move forward and checks that nothing else in the ledger changes.
- When a capability check stops waiting and the cleanup of its probe also
  fails, the error keeps its typed cause (deadline or stop), with the cleanup
  failure added as context. Before, both were joined into one new message:
  the text held both, but the typed cause, which only tests read, was lost
  when the cleanup took more than a second. The message now leads with the
  cleanup failure.

#### Changed

- `amplihack recipe run` has no time limit on its runner's capability
  checks: the one before every run and, for a run that uses Codex, the one
  before that. Before, each failed the run with `RUNNER_PROBE_FAILED` after
  ten seconds.
  - A runner that never answers `--capabilities` now keeps the run waiting,
    with nothing printed, until a stop signal or the parent run's exit.
  - A stop during a check ends the run there, with the signal's exit status,
    or 75 for a parent's exit.
  - A parent's exit before a check ends is recorded as `orphaned` from the
    check's error path, before the run folder exists.
  - The start-up freshness check and `amplihack install` keep their ten-second
    limit.
- The merge-authority goal-loop tests report every turn's records when a
  drive writes no turn decision.
