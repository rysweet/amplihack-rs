### A named model week alone makes no swap due

#### Fixed

- With `--overflow-ignores-model-week` naming a model, a live plan login
  whose only spent windows are weeks of named models is judged on its
  session and all-models week. That week alone no longer makes a swap due,
  so the watch neither moves off the login nor reads the logins whose week
  for that model is spent.
- A swap that per-model weeks alone make due never moves onto a plan login
  whose week for one of those models is at or above `--week-at`, with or
  without the flag.
- The watch's walk of the candidates counts a swap due only as the decision
  does. A live login that no profile owns, or one with a standing block, is
  not judged in this way, so the walk does not stop reading while the
  decision still needs a swap.
  ([#3799](https://github.com/rysweet/amplihack-rs/issues/3799))
