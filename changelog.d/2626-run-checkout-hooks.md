### A run's checkout runs the repository's hooks from its first commit

Fixes [#2626](https://github.com/rysweet/amplihack-rs/issues/2626).

#### Fixed

- A run's clone or worktree now gets the repository's `pre-commit` and
  `pre-push` hooks when it is made, so its first commit and first push run
  them. This applies to workflow and consensus worktree setup, the
  auto-drive PR worktree, the `--checkout-repo` clone, the launcher checkout,
  multitask workstream clones and recipe checkpoint commits. A repository
  without a `.pre-commit-config.yaml` is left alone, and nothing is installed
  over a configured `core.hooksPath`.
- Recipe-owned pushes stop with an `ERROR:` naming each missing hook when the
  checkout has a `.pre-commit-config.yaml` and lacks either hook. A bundle
  that lacks `workflow_repo_hooks.sh` fails the push instead of pushing
  unchecked.
- The build loop's agent pushes with
  `workflow_repo_hooks.sh require-for-push && git push`, so a worktree whose
  hooks could not be installed stops with that `ERROR:` before it pushes.
  `prepare-worktree` installs the hooks in the worktree it restores, adopts or
  puts on a fresh branch, and refuses one that still lacks them.
- Workflow and consensus worktree setup print a `WARNING:` naming
  `workflow_repo_hooks.sh` when their tools folder lacks it, instead of
  skipping the install silently.

#### Changed

- In a linked worktree the hooks directory is the clone's common one, so a
  run started from your own clone also installs both hooks there, and your
  later commits and pushes in that clone run them. An existing hook that
  `pre-commit` did not write is kept as `<hook>.legacy` and still runs.
  `pre-commit uninstall --hook-type pre-commit --hook-type pre-push` undoes
  this.
