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
  only while `send a prompt to continue` itself shows.
- `send a prompt to continue` is a screen the resume keys answer.
- The resume keys are never sent to Claude Code's account-change menu,
  whose first option is `Exit Claude Code`. The screen check refuses it
  with `screen-unrecognised` and `detail=account-change-menu`, and a prompt
  marker does not end the wait while that menu shows.

#### Changed

- Every `moved-on` line in `resume.log` carries a `detail` naming the check
  that decided it: `limit-screen-gone`, `stop-line-absent`,
  `screen-unreadable`, `no-tmux-pane` or a pane refusal reason.
