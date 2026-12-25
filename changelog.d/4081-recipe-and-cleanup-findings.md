### Small findings in the recipe run and cleanup commands (#4081)

#### Changed

- `recipe guide <PR URL>` skips a live run that cannot be reached, with a
  warning, and writes to the other folders. It used to refuse.

#### Fixed

- The staging folder of per-step model tiers is kept private and is not written
  through a symbolic link.
- A line that looks like a step header inside a prompt is no longer rewritten.
- A recorded folder that others can write is not used to look up a pull request.
  `recipe guide` and `recipe guidance show` name a live run left out this way.
- `cleanup` lists the Cargo target folders of a run whose `run.json` cannot be
  used.
- The warning about an unusable `run.json` no longer quotes values from it.

[#4081](https://github.com/rysweet/amplihack-rs/issues/4081)
