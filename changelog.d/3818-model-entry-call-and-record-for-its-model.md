### A login is checked for the host's model before a move, and a model record keeps it from that model only

#### Added

- `profile rotate` takes `--models MODEL[,MODEL]` (variable
  `AMPLIHACK_ROTATE_MODELS`): the models this host's sessions use, `Fable`,
  `Opus` or `Sonnet`. Any other label is refused. `rotate start` passes it
  to the background rotator. With no setting, every rule below is as it was.

#### Fixed

- On a host whose setting names a model, a move onto a login whose reading
  has no week for that model, and no record of a limit on it, now waits on
  one call on that login naming the model. An accepted call allows the
  move. A limit answer writes a record of a limit on that model for the
  login and keeps it out for the cycle, and the cycle decides again on the
  same readings. A failed exit, an empty answer or no answer writes nothing
  and the move goes ahead, with one line naming the cause. The call is made
  in the same loop as the call on a credit login, so a credit login gets one
  call, naming the model, and its answer decides entry as before, with the
  model named in the line. A failed exit or an empty answer to it does not
  decide entry: the credit login's own call, with no model named, is then
  made and decides. A limit answer on a credit login writes a credit record,
  which the model check calls on, naming the model, once a cycle until it
  ends. When the check under the lock moves the target onto a login that
  needs this call and had none, the cycle stays. Each login gets at most one
  such call in a cycle, and none is made by a dry run or after a stop
  request.
- On a host whose setting names models, a record of a limit on one model
  counts only when the setting names that model. A login with a Fable record
  is a target on a host whose sessions use Opus, and not on one whose
  sessions use Fable. Plan and credit records are treated alike. Measured
  per-model weeks are unchanged.
  ([#3818](https://github.com/rysweet/amplihack-rs/issues/3818))
