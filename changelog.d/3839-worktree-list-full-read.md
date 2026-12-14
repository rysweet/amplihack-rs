### Worktree listings are read whole before a match under pipefail

#### Fixed

- Three tools and four recipe suites piped `git worktree list --porcelain`
  into `grep -q` under `set -o pipefail`. When grep exits at its first match,
  git can get SIGPIPE and the pipeline returns 141, so a worktree or a branch
  that is listed read as missing. The review saw this from about 7 KB of
  listing. Each site now captures the listing first and then matches it
  ([#3839](https://github.com/rysweet/amplihack-rs/issues/3839)).
- `_amplihack_delete_run_branch` in `workflow_runtime_artifacts.sh` returns 2
  when the worktrees cannot be listed, and then deletes nothing, on origin or
  locally. It matches the listing inside the shell, with no temporary file or
  child process. Its callers keep finalization fail-soft, and
  `cleanup_run_created_branches` keeps such a branch in its manifest so a
  later finalization tries it again.
- `branch_is_checked_out_anywhere` in `workflow_worktree_deconflict.sh`
  returns 2 when git fails, and `name_is_free` treats that name as taken.
  The helper runs `main` only when it is executed, so a test can source it.
- The fresh-branch check in `autodrive_build_goal.sh` uses the new
  `build_worktree_listed` helper in `autodrive_build_lib.sh`. A git failure
  still ends the action as failed.
- In `test-issue-1494-1560-worktree-safety.sh`,
  `test-issue-1543-pr-head-worktree.sh` and `test-issue-2061-sweep-no-push.sh`,
  a git failure while listing worktrees is a harness error, never "not
  registered". In `test-default-workflow-reliability.sh` it fails the test.
- New `tests/issue_3839_worktree_list_full_read.sh` runs each tool site
  against more than 20 KB of listing, and shows that the old pipe, put back
  in scratch copies, misses. CI runs it. `tests/issue_3806_full_read_matches.sh`
  now builds a closing-reference list of about 175 KB.
