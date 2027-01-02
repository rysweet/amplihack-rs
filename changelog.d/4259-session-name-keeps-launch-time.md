### A long detached session name keeps its launch time

Fixes [#4259](https://github.com/rysweet/amplihack-rs/issues/4259).

#### Fixed

- A `recipe run --detach` session name over 80 characters now loses the end of
  the text before `{ts}` instead of the end of the name. A long repository
  folder name no longer cuts off the launch time, so two runs on one day no
  longer get the same name for that reason.
