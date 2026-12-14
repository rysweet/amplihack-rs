### Rotator credit fallback profile

#### Added

- `amplihack profile rotate --credit-fallback PROFILE` (or
  `AMPLIHACK_ROTATE_CREDIT_FALLBACK`) names one profile the host moves to,
  even with its usage reading full, when no plan login has room. The profile
  stays an ordinary plan candidate. The move is made only on an ALERT in
  which the live login and every other plan login are known to have no room,
  so an ALERT from the relief floor or from `--hold` never spends credits.
  Only a standing spend-limit block, a spend-limit report, or the cycle's
  keep-out and organisation rules keep the profile out. `rotate status` and
  `profile usage` show the profile; while a rotator runs, they take it only
  from that rotator's record.
  ([#3867](https://github.com/rysweet/amplihack-rs/issues/3867))
