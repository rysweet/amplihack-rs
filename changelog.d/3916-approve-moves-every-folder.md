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
  a `profile switch` that moves a login, and at each rotator move. The
  watch writes after a failed cycle too, unless the external rotator
  holds its lock; the one-shot `profile rotate` writes nothing after a
  failed cycle. A pair a running session drops when it saves its own copy
  comes back at the watch's next cycle, within one interval (600 seconds
  by default). The cycle, `profile add` and `profile switch` wait up to two
  seconds for the state lock, as the cycle already does; when it stays
  busy, nothing is written and one line says so.
- `knownAccounts` is read in the shape Claude Code writes: an object
  keyed by account uuid, each with its `organizations`.
- A folder's `.claude.json` that another process changed after it was
  read for the write is left as it is for that time, so the other write is
  kept.
- A cause that keeps a folder from being written is logged when it starts
  or changes, not at every cycle.
- Each profile folder keeps its own daily backups, in
  `claude-json-backups/profiles/<profile>/`, at most seven, each a full
  copy readable by its owner only. The `$HOME` backups stay where they
  were. `profile remove` removes the profile's backups.
- The rotate log gives one line of counts per folder written, naming the
  folder as `$HOME` or by its profile name.
