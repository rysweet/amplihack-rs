### Account moves are approved for every account pair in every Claude config folder

#### Changed

- Claude Code's `approvedAccountMoves` pairs now cover every ordered pair
  of known accounts, across organizations and across plan and credit
  logins ([#3916](https://github.com/rysweet/amplihack-rs/issues/3916)).
  The known accounts are every profile with a recorded account uuid and
  organization, and every account a config folder's `.claude.json`
  already names in `oauthAccount` or `knownAccounts`. An account without
  a uuid or an organization is in no pair.
- The pairs are written into `~/.claude.json` and into the `.claude.json`
  of each profile's own config folder. A folder whose file is missing is
  skipped. A folder that cannot be written is one warning and one rotate
  log line, and the other folders are still written.
- They are written after every rotator cycle that is not a dry run, the
  first one at start among them, after `profile login`, `profile add` and
  a `profile switch` that moves a login, and at each rotator move. A pair
  a running session drops when it saves its own copy comes back at the
  next cycle. The cycle, `profile add` and `profile switch` wait up to two
  seconds for the state lock; when it stays busy, the next cycle writes.
- Each profile folder keeps its own daily backups, in
  `claude-json-backups/profiles/<profile>/`. The `$HOME` backups stay
  where they were.
- The rotate log gives one line of counts per folder written, naming the
  folder as `$HOME` or by its profile name.
