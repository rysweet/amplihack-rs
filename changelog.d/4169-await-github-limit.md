### A wait pauses the run when GitHub's allowance is spent

Fixes [#4169](https://github.com/rysweet/amplihack-rs/issues/4169).

#### Fixed

- `amplihack recipe await` pauses the run when GitHub's allowance is spent at
  the check it makes before the pause, for `check`, `pr-merge` and `answer` on a
  pull request comment, as it already did for a `question`. Before, the run
  ended with status 1. Other `gh` failures still end it.
