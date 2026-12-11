### A plan login without session room no longer holds the move onto credits

#### Fixed

- A plan login above `--session-at` minus `--margin`, which no swap can
  take, no longer holds the rotator's move onto a marked credit login. Before,
  with `--session-at 95 --margin 3`, a login at 94% kept a spent host off
  its credit logins although the rotator could never move onto it
  ([#3765](https://github.com/rysweet/amplihack-rs/issues/3765)). Such a
  login still holds the API key.
- Such a login regains room at its session reset, as one above
  `--session-at` does. It holds the move onto credits when that reset is
  within `--overflow-wait`, and is read again when its stored reset has
  passed.
- `rotate status` counts a login as usable now only with that session room,
  under the running rotator's `--session-at` and `--margin`. The rotator
  records its margin in `rotator.json`; `gate.json` is unchanged, so an
  older auto-switch on the same host still reads it.

#### Changed

- `AMPLIHACK_PROFILE_USAGE_USABLE_SESSION_PCT` no longer changes the
  `rotate status` usable count. It sets the threshold for `profile usage`
  only, whose figures are unchanged. With no rotator running and neither
  `AMPLIHACK_ROTATE_SESSION_AT` nor `AMPLIHACK_ROTATE_MARGIN` set,
  `rotate status` counts a login as usable at or below 80% (the defaults of
  85 and 5), where before it counted one below 95%.
