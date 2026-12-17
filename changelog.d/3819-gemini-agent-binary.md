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
- A Gemini quota stop that states when it resets carries that instant. The
  run's verdict quotes it, its marker has it as `limit_resets_at`, and an
  auto-drive goal loop whose turns keep stopping on it waits until it comes,
  the Gemini login changes or guidance arrives.
- The goal loop's service and usage-limit waits, and `recipe guidance
  harness-wait` and `limit-wait`, accept `gemini`. `amplihack gemini` runs
  the start-up update check as the other launches do.
- The shipped Gemini tier ids, and the shapes of Gemini's JSON result and
  stop report that amplihack reads, are checked against the lines of Gemini
  CLI 0.74.0's released source that define them, frozen as test fixtures.
  A stop report is read bare, as 0.74.0 writes it, or after `[ERROR] `.
- A run whose agent binary is `gemini` turns off the recipe runner's own
  rate-limit retry (`AMPLIHACK_RATELIMIT_MAX_RETRIES=0`) unless the operator
  set it. Gemini CLI retries a 429 itself, and its stop report's
  `"code": 429` would otherwise have the runner relaunch every quota stop
  five times before the limit line was read.

#### Fixed

- The goal loop's recorded reason for a usage-limit or service wait names only
  the events it watches.
- A Gemini launch no longer removes the private home of an earlier launch
  whose Gemini still runs after its launcher was killed.
