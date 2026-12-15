### Login-event and rotator tests no longer depend on host load

Part of [#3914](https://github.com/rysweet/amplihack-rs/issues/3914).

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

#### Changed

- The merge-authority goal-loop tests report every turn's records when a
  drive writes no turn decision. The load-only failure itself is not fixed
  and is tracked in [#3921](https://github.com/rysweet/amplihack-rs/issues/3921).
