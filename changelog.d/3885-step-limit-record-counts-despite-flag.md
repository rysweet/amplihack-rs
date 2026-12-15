### A recorded step limit on the live login makes a move due

#### Fixed

- A standing step limit record for a model on the live plan login makes a
  move due, even when `--overflow-ignores-model-week` names that model.
  Before, the flag dropped the record's spent week, and the watch kept a
  login on which steps of that model stopped at the limit.
- With `--models` naming a model, that model's spent week on the live plan
  login makes a move due whatever `--overflow-ignores-model-week` says.
- Such a move goes only to a plan login whose week for that model is below
  `--week-at`. With none, the watch stays. The flag still keeps credit and
  pay-per-token logins out for a named model's week.
- When the live login's session or all-models week needs a swap on its own,
  the move is not narrowed by that model's week: it can still go to a plan
  login whose week for the model is spent, as before.
- The decision's note names the model and why its week counted.
  ([#3885](https://github.com/rysweet/amplihack-rs/issues/3885))
