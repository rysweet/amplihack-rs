### A credit login's limit on one model is recorded and ended by a call naming the model

#### Fixed

- A step whose attempt on a credit login meets a limit on one model, such as
  the Fable limit, records it in the rotate ledger with `credit` set and
  writes no block, so the login stays usable for its other models
  ([#3768](https://github.com/rysweet/amplihack-rs/issues/3768)).
- Once a cycle, the rotator makes one `claude -p --model <model>` call on
  each credit login with a standing record for that model. An accepted call
  ends the record; any other answer leaves it to its stated reset.
- While a step waits on such a limit, the rotator does not move onto a
  credit login whose record names that model when another usable credit
  login has none. A credit login whose entry call is declined or gets no
  answer is not usable, so the login holding the record is taken again
  when no other is left.
- The step's wait also ends when the record ends, including when the
  rotator ends it before the wait first reads the ledger. On a
  `$HOME/.claude` step with a rotator rotating logins, it ends on a login
  change only to a login with no record for the model. With no rotator running, the ledger's live
  login is not kept current, and the wait keeps the gate it had before.
- `rotate status` lists the standing one-model records.
