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
- The push recovery checks the hooks before its agent starts and ends with
  the same `ERROR:` when either is missing, so it no longer makes the push
  the stop prevented. The consensus push steps report `hooks_missing`, not a
  failed push, when the check stops them.
- Every agent prompt and message that tells an agent to push now gives the
  checked command, `workflow_repo_hooks.sh require-for-push && git push`, and
  its first-push form `... && git push -u origin HEAD`. The command stops
  with that `ERROR:` when it is run; nothing makes an agent run it.
- With `core.hooksPath` set, the `ERROR:` names the folder that must provide
  the hook and no longer advises `pre-commit install`, which refuses to run
  there. Every install passes `--allow-missing-config`, so a worktree on a
  branch without the config can still push through the shared hooks.
- The build loop's `prepare-worktree` installs the hooks in the worktree it
  restores, adopts or puts on a fresh branch, and refuses one that still lacks
  them.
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
