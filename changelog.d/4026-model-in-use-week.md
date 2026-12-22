### The rotator reads the week of the model in use every cycle and ranks the next login on it

Part of [#4026](https://github.com/rysweet/amplihack-rs/issues/4026).

#### Fixed

- On a host whose `--models` setting names a model, each cycle has a figure
  for that model's week on the live login that was read in that cycle. The
  usage endpoint gives none, so one `/usage` text run, for the live login
  alone, supplies it. The projected move then comes before the week is spent.
- Targets with room for the named models rank first, by the smaller of the
  model's room and the all-models room. A login with no figure for the model
  ranks beside those with one, on its all-models room, and is read for the
  model before it is taken. The choice is then made again on that figure.
  When the read fails or shows no named model, the login ranks after those
  with a figure and room, for that cycle. A login whose week for the model is
  spent ranks last.
- A candidate whose confirming read fails, HTTP 429 included, is passed over
  in the same cycle for the next one, whether or not the live login can still
  run. A candidate left unread after a read that answered gets a log line.
- The cycle line gives the age of a model figure that was not read in that
  cycle, as `model-cached=<n>s`, and `rotate status` names a model that no
  login has room for.
- With no model named, the ranking and the reads are as before, apart from
  the change for a failed confirming read. The credit and overflow rules are
  not changed.
