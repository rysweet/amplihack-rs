### The credit fallback is taken when the live login's read fails at its limit

Fixes [#3987](https://github.com/rysweet/amplihack-rs/issues/3987).

#### Fixed

- With no plan login with room, the rotator takes the `--credit-fallback`
  profile when the live login's read fails (for example with HTTP 429) and
  its last good reading shows the session, the all-models week or a counted
  model's week at 100%, or a step's limit record for it stands. Before, the
  failed read left its room unknown and the host waited for a plan reset.
  The taken line names the reason.
- A live login with unknown room, no standing record and no full last
  reading keeps the old line and decision.

#### Changed

- The `--credit-fallback` and `--overflow-wait` help, and the reference,
  state that `--overflow-wait` does not gate the credit fallback unless the
  profile is also marked overflow.
