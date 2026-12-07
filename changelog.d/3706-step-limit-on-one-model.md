### A step limit on one model counts as no room for that model

#### Fixed

- A step that fails at a limit on one model, such as the Fable limit,
  records it in the rotate ledger's `model_limits` for the login and model,
  until the reset the message states, held to seven days, or for seven days
  when it states none. It still writes no block, and the login keeps its
  room for every other model.
- While the record stands, the rotator reads the login as having that
  model's week at 100%, as it reads a measured spent model week. A live
  login with the record is moved off, to a login with room for that model
  first; a target with the record ranks behind every target with room for
  that model; and `--overflow-ignores-model-week` applies to it. A record
  with no stated reset ends once a later reading of the login shows a week
  for that model.
- The step's note line names the login, the model and the end of the
  record. A model limit that is not recorded now gives a line naming the
  model when there is no profile root, no rotate ledger or no login that
  can be told, where it gave none before.
- The swap record lists in `no_room_models` the models the new login has no
  room for. The limit-resume hook does not resume a session stopped by one
  model's limit onto a login listed without room for that model, and waits
  for the next swap. A stop that names no model is judged as before.
  ([#3706](https://github.com/rysweet/amplihack-rs/issues/3706))
