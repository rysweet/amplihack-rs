### Read a check with a conclusion and a completion time as finished

#### Fixed

- A check run or job that has both a conclusion and a completion time is now
  read as finished when its status still says it is in progress, and its
  conclusion says how it ended. CI waits, paused recipe runs, the
  expected-checks helper, the finalisation signal, the quality loop and the
  work summary apply this rule, so such a record no longer keeps them waiting
  ([#3628](https://github.com/rysweet/amplihack-rs/issues/3628)).

#### Added

- A CI wait writes the names of the pending checks to the turn's `wait.err`,
  once for each change of the set, or one line saying that no check is
  reported yet.
