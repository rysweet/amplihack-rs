### A rotate cycle cut by a stop signal writes no decision

#### Fixed

- A `watch` cycle that receives a stop signal no longer writes the
  decisions it could not finish. After the stop request it writes only its
  `wake: read` line, which counts the logins it did not read, and then
  `stop: signal received; cycle abandoned`. Before, it also wrote its cycle
  line, `wake: swap due ... no plan login has the session room a swap
  needs` and `overflow: block ... not lifted ... the call was cancelled`,
  although it had not read the plan logins and the stop had cancelled the
  calls. A tool reading the log took those lines as true and moved a host
  off a plan login with room
  ([#3782](https://github.com/rysweet/amplihack-rs/issues/3782)).
- A stop that arrives after measurement is handled the same way. A stop
  during the live login's re-read ends the cycle before its cycle line. A
  stop during the call on a credit login the cycle would move to no longer
  writes `overflow: credit login ... not entered this cycle; ... the call
  was cancelled`, and no further credit login is called.
- A cycle that runs to its end writes the same lines as before.
