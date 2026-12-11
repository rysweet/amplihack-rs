### Rotator moves between plan logins hold Claude Code's account-move approval

#### Changed

- Off by default. With `AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES=1` in the
  rotator's environment, when the rotator swaps between plan logins, the
  same write that puts the
  incoming `oauthAccount` in `~/.claude.json` adds the pair from the outgoing
  login to the incoming one to `approvedAccountMoves`, Claude Code's record of
  `Continue, and don't ask again`. An approved pair that ends at the outgoing
  login and starts at another plan login is carried on to the incoming login.
  A hand switch, a move onto or off an overflow login or an API key, and a
  recovery write nothing. Each swap that adds a pair writes one line to the
  rotate log, naming the two profiles and the number of pairs written. The
  file is not read again, so the line does not show that a running session
  kept the pair when it next saved `~/.claude.json`.
- Whether a running session reads the held pair before it refuses with
  `nothing was sent`, or shows no menu because of it, has not been shown;
  the key format is inferred from strings in the Claude Code binary. That
  is why the write needs the variable: without it, nothing is added to
  `~/.claude.json` and no approval line is logged.
- The pairs are never pruned: with `N` distinct plan logins the rotator adds at most
  `N × (N − 1)` keys, and a pair it wrote cannot be told apart from one a
  person approved.

#### Added

- `amplihack-hooks move-resume`, a background `Stop` hook registered beside
  `limit-resume`, goes on with a session a rotator move between plan logins
  stopped ([#3777](https://github.com/rysweet/amplihack-rs/issues/3777)). It
  proves the session's pane, reads it once and takes at most one step on a
  screen it recognises by text: `nothing was sent` gets the resume keys, and
  the account-change menu gets Enter only while `Continue, and don't ask
  again` is the selected line. It never sends Enter while `Exit Claude Code`
  is selected, sends no keys to any other screen, moves no cursor and never
  exits 2. No event between steps has been shown (a tmux `alert-activity`
  hook, tried with stand-in output by
  `scripts/probe-tmux-activity-hook.sh`, runs at most once for a window in
  a detached session), so the account-change
  menu that the resume keys bring up, the confirm screen after the menu,
  and a menu with another option selected wait for a person. On the
  refusal path the hook removes only the first wait, at `nothing was
  sent`, unless Claude Code honours the held pair and shows no menu, which
  has not been shown. A move made while the session is idle is deferred to
  the hook of the next turn. The hook knows a rotator move between plan
  logins from the swap record's `rotator_plan_move`, which the rotator's
  cycle writes with the move, so later quiet cycles do not hide it; a
  deferral that no longer qualifies (another login is live) is logged as
  `not-resumed` with `deferral-dropped`.
- Not observed: that Claude Code raises `Stop` for a turn it refuses with
  `nothing was sent`, and which menu option it selects by default.
- Cost: every session with auto-switch on now keeps one waiting hook
  process, with inotify watches and a pidfd, between turns, for up to 7
  days. A newer `move-resume` hook for the same session ends the older one
  (`moved-on` with `superseded`), so turns started without a typed prompt,
  such as a `limit-resume` wake, do not add waiters. Each rotator swap wakes all of them to read the swap record, and a
  qualifying swap costs each a pane check and one `tmux capture-pane`.
  Each waiting process holds its own inotify instance, counted against
  `fs.inotify.max_user_instances` (128 by default on many distributions);
  so a hook counts the instances free for the user (the limit less the
  `anon_inode:inotify` descriptors open under `/proc` in the user's
  processes) and arms only while more than 32 are free. Otherwise it sets
  up no watch, leaves any older waiter in place and logs `watch-lost` with
  `inotify-reserve`, or `inotify-unknown` when the count cannot be taken,
  so the waiting hooks of all sessions together stop short of the last 32
  instances and other programs do not reach `EMFILE` because of them.
- Not a fix for issue #3777 as a whole. On the refusal path only the first
  wait, at `nothing was sent`, is removed, and only if Claude Code raises
  `Stop` for the refused turn; the account-change menu after it, and its
  confirm screen, still wait for a person.
