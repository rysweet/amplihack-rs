### Test a due swap onto a target with a model-limit record, standing and expired

#### Changed

- When a due swap's confirming reread of a target comes back unknown, for
  example with HTTP 429, and the reading the decision used carries a
  step's record of a limit on one model, the
  `reject: <name> reading unknown (<label>)` line now ends with
  `; no room for <model> until <time>` for each such record. Before, the
  line named no record. The gate's decision is unchanged.
- New behaviour tests run the rotate cycle on a due swap onto a target
  whose reread answers HTTP 429. While the target's Fable record stands,
  with or without a stated reset, the live login stays. With the default
  settings the record leaves the target no room, so the decision does not
  choose it and nothing is read again. With
  `--overflow-ignores-model-week Fable` and an overflow login, the target
  is chosen and read again once, and the line that rejects it names the
  record. Both hold for a reading made in the cycle and for one kept from
  a recent cycle. Once the record has ended, the swap goes ahead on the
  target's reading, and the swap line says it was not confirmed
  ([#3714](https://github.com/rysweet/amplihack-rs/issues/3714)).
