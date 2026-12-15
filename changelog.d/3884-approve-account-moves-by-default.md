### Account moves among one organization's plan logins are approved in advance

#### Changed

- Claude Code's `approvedAccountMoves` pairs are now written by default
  ([#3884](https://github.com/rysweet/amplihack-rs/issues/3884)).
  `--approve-account-moves off` or `AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES`
  set to `0` or `off` turns it off; `1` or `on` turns it on, an empty
  variable counts as unset, and any other value counts as off with one
  warning. Before, it was off unless the variable was `1`, and a rotator
  started by `rotate start` or autostart never saw the variable, so it
  wrote no pair. Such a rotator now writes pairs unless the setting is
  off where it starts: the setting is resolved there and passed to the
  background rotator as the flag. No run has yet shown that a session
  already running reads pairs written after it started, so a standing
  session can still stop at the account-change menu after a rotator move.
- Each write adds both directions of every pair among the plan logins
  signed in to the target's organization, not only the pair from the
  outgoing login. The rotator does it in the same write that puts the
  incoming `oauthAccount` in place, and an accepted `profile login` of a
  plan profile does it too, once the account it was accepted with is
  recorded. A login in another organization, a credit login, an API-key
  login and a login without both an account uuid and an organization uuid
  get no pair. A rotator move that adopts the live login pairs the adopted
  login like any other plan login of the incoming organization.
- The write reads `~/.claude.json` again just before it replaces it,
  merges into that content, adds only missing pairs and replaces the file
  atomically. A pair already present keeps its value, so a `false` a
  person chose is no longer overwritten. Nothing is removed. A write by
  another process that lands between that read and the replace is lost.
- When a pair is missing, the file is backed up once a day to
  `<root>/.auto-switch.d/rotate/claude-json-backups/<YYYY-MM-DD>.json`,
  before the read the merge uses. The backup is written under a temporary
  name in that folder and then takes the dated name without replacing
  one, so a write cut short never stands as the day's backup. The seven
  newest daily backups are kept and older ones are removed.
- The rotate log line now gives two counts, pairs added and pairs already
  present, and names no profile, address or id. When the overflow marks,
  the profile root or `~/.claude.json` cannot be read, the backup cannot
  be kept, or `profile login` cannot replace `~/.claude.json`, no pair is
  added, and a warning and a rotate log line say why.
