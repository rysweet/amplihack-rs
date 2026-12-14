### Rotator credit fallback profile

#### Added

- `amplihack profile rotate --credit-fallback PROFILE` (or
  `AMPLIHACK_ROTATE_CREDIT_FALLBACK`) names one profile the host moves to,
  even with its usage reading full, when no plan login has room. The profile
  stays an ordinary plan candidate. The move is made only on an ALERT in
  which the live login has no room and no other plan login has room by the
  cycle's own target rules (apart from the week ceiling), so a plan login in
  the margin band below 100% does not keep it out, and an ALERT from the
  relief floor never spends credits. Only an active spend-limit or
  credit-limit block, a spend-limit report, or the cycle's keep-out and
  organisation rules keep the profile out. While the host is on it for want
  of plan room, the ledger and the swap record give it room as for a credit
  login, so waiting steps and sessions resume, and the swap record marks
  the move as one between plan logins, so the login-move resume hook
  continues sessions that show the account-change menu. Each cycle writes
  one line about the profile to the rotate log, for the decision the cycle
  ends with; it names any plan login the cycle did not read. A rotator or
  autostart launch whose setting names no profile in the store does not
  start, and the error names the flag or variable. `rotate status` and `profile usage`
  show the profile; while a rotator runs, they take it only from that
  rotator's record, and `rotate status` shows `unknown` when it cannot be
  read.
  ([#3867](https://github.com/rysweet/amplihack-rs/issues/3867))
