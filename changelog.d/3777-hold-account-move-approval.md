### Rotator moves between plan logins hold Claude Code's account-move approval

#### Changed

- When the rotator swaps between plan logins, the same write that puts the
  incoming `oauthAccount` in `~/.claude.json` adds the pair from the outgoing
  login to the incoming one to `approvedAccountMoves`, Claude Code's record of
  `Continue, and don't ask again`. An approved pair that ends at the outgoing
  login and starts at another plan login is carried on to the incoming login.
  A hand switch, a move onto or off an overflow login or an API key, and a
  recovery write nothing. Each swap that adds a pair writes one line to the
  rotate log, naming the two profiles.
- Whether a running session reads the held pair before it refuses with
  `nothing was sent` has not been shown, so
  [#3777](https://github.com/rysweet/amplihack-rs/issues/3777) stays open.
