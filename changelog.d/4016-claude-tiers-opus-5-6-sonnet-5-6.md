### The shipped Claude tiers name Opus 5.6 and Sonnet 5.6

Fixes [#4016](https://github.com/rysweet/amplihack-rs/issues/4016).

#### Changed

- The shipped `strong` tier on Claude-compatible tools, and the model
  amplihack passes when nobody chose one, are `claude-opus-5-6[1m]`. They
  were `claude-opus-5[1m]`. The context window stays at 1M tokens, and
  `strong` still asks for `--effort xhigh`.
- The shipped `standard` tier is `claude-sonnet-5-6`. It was
  `claude-sonnet-5-5`. `fast` stays on `claude-haiku-5-5`, and the Codex,
  Copilot and Gemini columns do not change.
- An install with its own `model-tiers.toml` keeps the cells it wrote and
  takes the new ids for the others. `model.force`, `AMPLIHACK_FORCE_MODEL`
  and `AMPLIHACK_DEFAULT_MODEL` work as before.
- Claude Code 2.1.354 is the oldest version seen to accept both ids as models
  it knows. Older versions tried, back to 2.1.333, run both with the 1M
  window and print an `unrecognized_model` line on stderr.
- To stay on the earlier models, name them in
  `~/.amplihack/model-tiers.toml`. A cell replaces the shipped one whole, so
  the `strong` cell restates its effort:

  ```toml
  version = 1

  [claude.strong]
  model = "claude-opus-5[1m]"
  effort = "xhigh"

  [claude.standard]
  model = "claude-sonnet-5-5"
  ```

  For a launch that is not a recipe step, set `AMPLIHACK_DEFAULT_MODEL`. A
  recipe step that declares no tier, or whose tier falls back, reads neither
  those cells nor that variable. `model.force` and `AMPLIHACK_FORCE_MODEL`
  change its model, and they pin every step.
