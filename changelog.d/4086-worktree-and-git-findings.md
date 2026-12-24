### Fixed

- Worktree and Git tools (#4086): the runtime folder under the temporary
  directory is per user and private; a kept branch that is only behind its
  upstream is fast-forwarded; the push step refuses a branch other than the one
  setup reported; the crusty round loads its helpers from the launch tools
  folder only; failures from `git worktree list` are no longer read as an empty
  list; worktree exclude lines are written with safeguards; `plugin install`
  passes `--` to `git clone`; and the unused tools-directory script is removed.
