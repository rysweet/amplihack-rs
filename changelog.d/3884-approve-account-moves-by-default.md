### Account moves among one organization's plan logins are approved in advance

#### Changed

- Claude Code's `approvedAccountMoves` pairs are now written by default,
  so a rotator move between plan logins no longer stops a standing session
  at the account-change menu
  ([#3884](https://github.com/rysweet/amplihack-rs/issues/3884)).
  `AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES=0` turns it off; before, it was
  off unless the variable was `1`.
- Each write adds both directions of every pair among the plan logins
  signed in to the target's organization, not only the pair from the
  outgoing login. The rotator does it in the same write that puts the
  incoming `oauthAccount` in place, and an accepted `profile login` of a
  plan profile does it too. A login in another organization, a credit
  login, an API-key login and a login without both an account uuid and an
  organization uuid get no pair.
- The write reads `~/.claude.json` again once the pairs are known, merges
  into that content, adds only missing pairs, keeps every other key and
  replaces the file atomically. A pair already present keeps its value,
  so a `false` a person chose is no longer overwritten. Nothing is
  removed.
- Before a write that adds a pair, the file is backed up once a day to
  `<root>/.auto-switch.d/rotate/claude-json-backups/<YYYY-MM-DD>.json`.
- The rotate log line now gives two counts, pairs added and pairs already
  present, and names no profile, address or id.
