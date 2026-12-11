### A stopped automatic continue no longer ends the limit-resume wait

#### Fixed

- A prompt marker written by Claude Code's own automatic continue no longer
  ends the `limit-resume` wait as `moved-on` when a login change stops that
  continue and leaves the session at `send a prompt to continue`. The next
  swap record with room resumes the session with the existing keys
  ([#3771](https://github.com/rysweet/amplihack-rs/issues/3771)).
- At the prompt event the hook proves the pane and reads it once, and keeps
  waiting while any usage-limit phrase shows, since the marker can wake it
  before the stop line is drawn. The re-check before a resume keeps going
  while `send a prompt to continue` or the spend-limit menu (`What do you
  want to do?`) shows, so a marker that lands before the swap record, with
  the stop line not yet drawn, does not strand the session at the menu.
- `send a prompt to continue` is a screen the resume keys answer.
- The resume keys are never sent to Claude Code's account-change menu,
  whose first option is `Exit Claude Code`. The screen check refuses it
  with `screen-unrecognised` and `detail=account-change-menu`, and a prompt
  marker does not end the wait while that menu shows. The menu is found
  from a line that is `Exit Claude Code` or `Exit and stop tasks` on its
  own, so the words inside conversation output do not count.
- The stop line, the spend-limit menu and the account-change menu hold a
  pane only when no conversation turn (`> prompt`, a `●` reply line or
  `esc to interrupt`) follows them on screen. A stop line left in view above
  a person's turn no longer keeps the wait, and the screen check refuses
  such a screen with `detail=turn-in-view`, so Escape is never sent into a
  running turn.

#### Changed

- `amplihack profile switch` writes the swap record when it moves a login,
  under the rotate lock, as a rotator swap does. Sessions waiting at a usage
  limit now resume after a hand switch onto a login with room; before, the
  limit-resume hook saw no record and waited silently.

- Every `moved-on` line in `resume.log` carries a `detail` naming the check
  that decided it: `limit-screen-gone`, `stop-line-absent`,
  `screen-unreadable`, `no-tmux-pane` or a pane refusal reason.
