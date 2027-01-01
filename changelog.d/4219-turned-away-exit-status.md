### A turned-away launch ends with exit status 83

Fixes [#4219](https://github.com/rysweet/amplihack-rs/issues/4219).

#### Changed

- `amplihack <program>` ends with status 83 and writes one
  `amplihack.launch.turned_away reason=...` line on standard error when no
  runnable program is found. `amplihack claude` and `amplihack launch` do the
  same when the sign-in is rejected, or when a usage limit or a 429 meets a
  recipe step with the wait switched off. A turn that ran and failed keeps its
  status.
- A recipe `-p` step is supervised with the usage-limit wait off too, so its
  standard output is held until the step ends. No wait is added; auto-switch
  still reruns a step under another profile as before.
