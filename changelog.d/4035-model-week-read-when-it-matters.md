### The rotator runs the `/usage` text for the live login only when the model's week could matter

Fixes [#4035](https://github.com/rysweet/amplihack-rs/issues/4035).

#### Fixed

- On a host whose `--models` setting names a model, the rotator ran the
  `/usage` text for the live login in every cycle, a second usage request
  that brought HTTP 429 answers sooner. It now runs it only when the stored
  week of the model no longer answers: when that week can have reached
  `--week-at`, or 100% once it is at or above `--week-at`, counted at two
  points for each point of the all-models week since it was read, when the
  all-models week has risen by 5 points, or when it is lower or in another
  window. In the other cycles the stored week stands and the cycle line shows
  its age as `model-cached=<n>s`.
- When the text run fails, the login is judged on the stored week with that
  rise, so the move still comes before the week is spent. A target whose own
  stored week can have risen as far is then passed over. A stored week at or
  above `--week-at` stands as it is: the move is due already, and a rise that
  nobody read does not let the credit fallback be taken.
- A model's week that was not read in a cycle is no longer a point of the
  live series, so its rise over several cycles is not projected as the rise
  of one.
- `usage.json` keeps, with each model's week, the all-models week of the
  reading that gave it (`all_models`), and is written without indentation, so
  the readings of 80 logins stay below its size limit of 64 KiB. An older
  binary rejects a file with the new field: restart running rotators and
  supervisors after the upgrade.
