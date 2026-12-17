### Gemini CLI as an agent binary

#### Added

- `AMPLIHACK_AGENT_BINARY=gemini` runs recipe steps and auto-mode turns on
  Gemini CLI, with amplihack's prompts, hooks, model tiers and limit stops
  ([#3819](https://github.com/rysweet/amplihack-rs/issues/3819)).
- Each headless Gemini launch inside a run appends its token counts to
  `agent-usage.jsonl` in the run directory. A launch that records none
  prints one warning with the reason.
- A process that Gemini started and that keeps its output pipe open does
  not hold up the step: amplihack stops reading five seconds after Gemini exits.
