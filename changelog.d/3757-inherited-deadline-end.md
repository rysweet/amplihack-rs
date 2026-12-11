### A full login's wait that reaches the deadline it kept ends `inherited deadline`

#### Fixed

- When the rotator swaps a step's `~/.claude` onto a full login with no
  recorded reset, the new wait keeps the deadline of the wait it replaced.
  At that deadline it now ends with `end reason=inherited deadline`, not
  `reset reached`, because nothing recorded room on the new login. The step
  still runs again once. A limit on that retry is no longer logged
  `reentered`. A deadline from a block the rotate ledger records on the new
  login still ends `reset reached`, including one equal to the kept
  deadline. So does a kept `bound=earliest_reset+margin` deadline: it is the
  recorded end of another login's block, the retry moves to that login, and
  a limit on it is still logged `reentered`.
