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
  set it, and `amplihack gemini` retries instead. Gemini's stop report
  carries `"code": 429` for every quota stop, so the runner would relaunch a
  quota that lifts in hours five times. `amplihack gemini` reads the report
  and starts Gemini again, within the runner's bounds, only after a capacity
  shortage, a stated reset of at most five minutes or a retryable 429. A
  nested run on another binary gets the runner's retry back. A run started
  from a pipe is retried too. A pipe or socket on stdin gives each launch no
  stdin, and stderr says so, unless `AMPLIHACK_GEMINI_STEP_STDIN=read` is set;
  then it is read once, at most 8 MiB, and given to every launch. A non-empty
  file on stdin is reopened from its offset for every launch.

#### Fixed

- The goal loop's recorded reason for a usage-limit or service wait names only
  the events it watches.
- A Gemini launch no longer removes the private home of an earlier launch
  whose Gemini still runs after its launcher was killed.
