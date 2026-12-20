### A failed live read with evidence of no room moves the host

Part of [#3994](https://github.com/rysweet/amplihack-rs/issues/3994).

#### Fixed

- When the live plan login's read fails, HTTP 429 included, and a step's
  limit record for a counted model stands on it, or its last good reading
  shows the session, the all-models week or a counted model's week at 100%,
  the rotator moves in that cycle to a plan login with room for that model,
  as it does after a good read. Before, a 429 was a stay and other failures
  waited for the third failed read in a row.
- The swap line ends with the reason, in the words the credit fallback's
  taken line uses (#3987).
- The watch cycle reads on to the plan login with room, and the target gate
  treats the live login as one that cannot run, as for a limit event. So
  does the hold after a 429 on a credit login the cycle did not read (#3734):
  with no plan login with room, the move onto that credit login stands.
- With no such evidence a failed live read is decided as before. A record
  for a model `--models` does not count, or one that
  `--overflow-ignores-model-week` names, moves nothing. The credit fallback
  and live overflow logins keep their own rules.
