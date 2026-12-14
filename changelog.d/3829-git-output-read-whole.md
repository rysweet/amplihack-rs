### Recipe steps read Git's whole output and stop when Git fails

#### Fixed

- The existing-branch worktree lookup in `workflow-worktree.yaml` and
  `consensus-issue-worktree.yaml`, and the changed and untracked file check in
  `smart-execute-routing.yaml`, no longer close Git's output early. In a
  repository with many worktrees or files, Git was cut off and the step ended
  with status 141 under `pipefail`. Each step now captures Git's whole output
  before reading it, and stops with an error message when Git fails, whatever
  shell options the step runs under. Before, a Git failure in the consensus
  block or the file check read as "no worktree" or "no changed files".
  `amplifier-bundle/recipes/tests/test-issue-3829-drain-git-output.sh` runs
  the steps as the recipe runner does, and the Lint & Format job runs it.
  ([#3829](https://github.com/rysweet/amplihack-rs/issues/3829))
