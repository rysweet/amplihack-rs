### Worktree steps and tools stop when Git fails

#### Fixed

- The Operations file check in `smart-execute-routing.yaml` compares the
  output of `git rev-parse --is-inside-work-tree` with `true`. A bare
  repository or a `.git` folder prints `false` and exits 0, so the step now
  skips there instead of failing.
- The existing-branch path in `consensus-issue-worktree.yaml` stops with a
  message when it cannot read the worktree listing or when `git worktree add`
  fails. Before, it printed `"setup_complete": true` for a worktree it had not
  made.
- The setup steps in `workflow-worktree.yaml` and
  `consensus-issue-worktree.yaml` capture `git worktree list` whole and stop
  when Git fails, where `|| true` read a failure as "no worktree".
- `workflow_worktree_sweep.sh cleanup_on_failure`,
  `workflow_worktree_deconflict.sh resolve` and `workflow_branch_name.sh`
  capture `git worktree list` whole before they match it, and exit 2 when Git
  cannot list the worktrees. Before, a Git failure read as "no worktree holds
  this branch". `cleanup_on_failure` then archives and removes nothing.
  The old `cleanup_on_failure` ended with Git's own status when Git failed,
  and with status 141 on a large listing even when Git worked, having removed
  nothing. With a working Git it now exits 0 and removes the worktree.
  ([#3843](https://github.com/rysweet/amplihack-rs/issues/3843),
  [#3844](https://github.com/rysweet/amplihack-rs/issues/3844))
