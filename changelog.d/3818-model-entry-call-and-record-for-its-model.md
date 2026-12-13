### A login is checked for the host's model before a move, and a model record keeps it from that model only

#### Added

- `profile rotate` takes `--models MODEL[,MODEL]` (variable
  `AMPLIHACK_ROTATE_MODELS`): the models this host's sessions use, `Fable`,
  `Opus` or `Sonnet`. An unknown label produces an error identifying the
  supplied label and exits 1. `rotate start` passes it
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
  made and decides. A limit answer to the call naming the configured model
  writes only an ordinary model record, on plan and credit logins alike,
  without a whole-login block or associated ALERT. It ends at a usable
  stated future reset or seven days after recording, whichever comes first;
  without a usable reset it uses seven days. It starts no recurring model
  check or companion block check. Unscoped calls and hosts without the
  setting retain whole-login handling (issue #3824). When the check under
  the lock moves the target onto a login that
  needs this call and had none, the cycle stays. Each login gets at most one
  such call in a cycle, and none is made by a dry run or after a stop
  request.
- Credit records and spend blocks written by the #3820 entry path are left
  to end; a block can be cleared with `profile overflow clear`. No host has
  set `--models` yet, so none are expected.
- On a host whose setting names models, a record of a limit on one model
  counts only when the setting names that model. A login with a Fable record
  is a target on a host whose sessions use Opus, and not on one whose
  sessions use Fable. Plan and credit records are treated alike. Measured
  per-model weeks are unchanged.
  ([#3818](https://github.com/rysweet/amplihack-rs/issues/3818))
