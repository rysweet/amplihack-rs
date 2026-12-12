### A credit login's limit on one model is recorded and ended by a call naming the model

#### Fixed

- A step whose attempt on a credit login meets a limit on one model, such as
  the Fable limit, records it in the rotate ledger with `credit` set and
  writes no block, so the login stays usable for its other models
  ([#3768](https://github.com/rysweet/amplihack-rs/issues/3768)).
- Once a cycle, the rotator makes one `claude -p --model <model>` call on
  each credit login with a standing record for that model. An accepted call
  ends the record; any other answer leaves it to its stated reset. A call
  that gets no answer from the login, for a cause on this host, writes one
  `model limit: ... not ended this cycle` line to the rotate log naming the
  cause.
- No such call is started once a stop is requested, as for the calls that
  lift blocks ([#3782](https://github.com/rysweet/amplihack-rs/issues/3782)).
- While a step waits on such a limit, the rotator does not move onto a
  credit login whose record names that model when another usable credit
  login has none. A credit login whose entry call is declined or gets no
  answer is not usable, so the login holding the record is taken again
  when no other is left. A step that cannot write its wait marker prints
  one stderr line naming the cause, and the rotator reads only names of the
  marker's form, so it never removes a marker a step is still writing.
- The step's wait also ends when the record ends, including when the
  rotator ends it before the wait first reads the ledger. On a
  `$HOME/.claude` step with a rotator rotating logins, it ends on a login
  change only to a login with no record for the model. With no rotator running, the ledger's live
  login is not kept current, and the wait keeps the gate it had before.
- `rotate status` lists the standing one-model records.
- A step that meets a one-model limit and is then rerun by auto-switch
  under another profile keeps the model, the credit login and the record
  of the attempt that timed its wait. A limit met on the rerun no longer
  changes what the wait holds back or watches.

#### Upgrade

- An older amplihack binary does not read `credit`. It judges a credit
  record against the seven-day rule for one-model records and drops one
  that runs longer, such as a monthly Fable record, when it loads the
  ledger, and loses it when it saves the ledger. Until every rotator and
  step on a host runs this release, such a record can be lost, and the
  login then behaves as it did before this change. Restart rotators when
  this release is installed.
