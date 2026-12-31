# Auto Mode on the Generic Turn Loop (`AutoModeChannel`)

> The auto-mode loop in `crates/amplihack-cli/src/commands/auto_mode/` runs on
> [`amplihack_turn::run_session_loop`](signal-channel.md#crate-api-reference),
> driving an [`AutoModeChannel`](#automodechannel) that implements the reusable
> [`amplihack_turn::Channel`](#the-channel-contract) trait, over an
> [`AutoModeRunner`](#automoderunner) that implements
> [`amplihack_turn::AgentSession`](#the-agentsession-contract).

Auto mode is a core CLI path and depends directly on `amplihack-turn`.

---

## Contents

- [Why this exists](#why-this-exists)
- [Architecture](#architecture)
- [The generic driver loop](#the-generic-driver-loop)
- [The `AgentSession` contract](#the-agentsession-contract)
- [The `Channel` contract](#the-channel-contract)
- [`TurnOutput::exit_code`](#turnoutputexit_code)
- [`AutoModeRunner`](#automoderunner)
- [`AutoModeChannel`](#automodechannel)
  - [Phase state machine](#phase-state-machine)
  - [`next_prompt` (LISTEN)](#next_prompt-listen)
  - [`publish_output` and the state machine](#publish_output-and-the-state-machine)
  - [Terminal state and exit code](#terminal-state-and-exit-code)
  - [Required-turn failure semantics](#required-turn-failure-semantics)
  - [Appended-instruction handling](#appended-instruction-handling)
- [`run_auto_mode` wiring](#run_auto_mode-wiring)
- [Exit-code contract](#exit-code-contract)
- [Loop behavior](#loop-behavior)
- [Configuration](#configuration)
- [Examples](#examples)
- [Testing](#testing)
- [FAQ](#faq)

---

## Why this exists

Auto mode and Signal share the LISTEN → run turn → REPLAY loop in
[`amplihack-turn`](signal-channel.md#crate-api-reference). Auto mode separates
execution from decisions about the next phase.

- The **execution** concern (run one prompt in a subprocess, capture stdout and
  the exit code) becomes an [`AutoModeRunner`](#automoderunner) that implements
  `AgentSession`.
- The **control-flow** concern (the phase state machine, completion detection
  and verification, appended-instruction ingestion, logging, and terminal
  status) becomes an [`AutoModeChannel`](#automodechannel) that implements
  `Channel`.

Both channels delegate turn ordering to `run_session_loop`.

---

## Architecture

```
run_auto_mode  (sync CLI entry point)
      │
      │  block_on(current-thread runtime)
      ▼
run_session_loop(&mut AutoModeRunner, &mut AutoModeChannel)   ← amplihack-turn
      │
      │   loop {
      │     channel.next_prompt()      ← LISTEN: which phase, what prompt?
      │     session.run_turn(&prompt)  ← EXECUTE: run subprocess, capture output
      │     channel.publish_output(&o) ← REPLAY: advance state machine
      │   }
      ▼
AutoModeRunner (AgentSession)          AutoModeChannel (Channel)
  • holds PromptExecutor                 • owns the phase cursor / state machine
  • run_turn → run_prompt verbatim       • CompletionSignalDetector
  • maps ExecutionResult → TurnOutput    • CompletionVerifier
    .with_exit_code(code)                • WorkSummaryGenerator
  • executor Err → TurnError::Exec       • process_appended_instructions
  • ran-but-non-zero is Ok, NOT an err   • terminal exit_code + abort + AutoModeState
```

The runner is deliberately **dumb**: it executes a prompt and carries the
per-turn exit code back to the channel. The channel is **authoritative** for all
control flow. This split is forced by the loop ordering (below): the only place
a turn's result is handed back to the channel is `publish_output`, so that is
where the state machine must live.

---

## The generic driver loop

`run_session_loop` (in `amplihack-turn`) drives one session from one channel
until the channel closes:

```rust
loop {
    match channel.next_prompt().await? {
        NextPrompt::Ready(prompt) => {
            let out = session.run_turn(&prompt).await?;
            channel.publish_output(&out).await?;
        }
        NextPrompt::Idle   => tokio::time::sleep(IDLE_BACKOFF).await,
        NextPrompt::Closed => break,
    }
}
Ok(())
```

The cycle is strictly `next_prompt → run_turn → publish_output`. Auto mode's
executor is a **synchronous, serial** subprocess, so `AutoModeChannel` never
returns `NextPrompt::Idle` — there is never "nothing to run yet." It returns
`Ready(prompt)` for the current phase, or `Closed` once the run is complete,
stopped, or errored.

---

## The `AgentSession` contract

```rust
#[allow(async_fn_in_trait)]
pub trait AgentSession {
    async fn run_turn(&mut self, prompt: &str) -> TurnResult<TurnOutput>;
    fn session_id(&self) -> &str;
}
```

`run_turn` runs ONE turn to natural completion and returns its
[`TurnOutput`](#turnoutputexit_code), or a `TurnError` on failure.
`session_id` returns the stable id of the driven session.

---

## The `Channel` contract

```rust
#[async_trait]
pub trait Channel: Send {
    fn id(&self) -> ChannelId;

    async fn publish_output(&mut self, out: &TurnOutput) -> ChannelResult<()> {
        let _ = out;
        Ok(())
    }

    async fn next_prompt(&mut self) -> ChannelResult<NextPrompt>;
}

pub enum NextPrompt {
    Ready(String),
    Idle,
    Closed,
}
```

`AutoModeChannel` overrides the default no-op `publish_output` because that is
where its state machine lives.

---

## `TurnOutput::exit_code`

`TurnOutput` carries the subprocess exit code separately from stdout.

```rust
pub struct TurnOutput {
    text: String,
    exit_code: Option<i32>,
}

impl TurnOutput {
    /// Sets `exit_code = None`.
    pub fn from_text(text: impl Into<String>) -> Self { /* ... */ }

    /// The agent's response, captured verbatim.
    pub fn text(&self) -> &str { &self.text }

    /// Builder: attach an exit code. Last write wins.
    #[must_use]
    pub fn with_exit_code(mut self, code: i32) -> Self {
        self.exit_code = Some(code);
        self
    }

    /// The subprocess exit code for this turn, if one was recorded.
    #[must_use]
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }
}
```

Contract:

| Constructor / call             | `text()`   | `exit_code()` |
| ------------------------------ | ---------- | ------------- |
| `from_text(s)`                 | `s`        | `None`        |
| `from_text(s).with_exit_code(n)` | `s`      | `Some(n)`     |
| `.with_exit_code(a).with_exit_code(b)` | `s` | `Some(b)`     |

Consumers must treat
`exit_code()` as data only — compare/branch on it, never index, allocate, or
cast on it — and must handle `None` without panicking (no `.unwrap()`).

---

## `AutoModeRunner`

`AutoModeRunner<E: PromptExecutor>` is the "dumb" execution half. It holds the
`PromptExecutor` and the fixed per-run context and implements `AgentSession`.

```rust
impl<E: PromptExecutor> AutoModeRunner<E> {
    pub fn new(
        executor: E,
        tool: AutoModeTool,
        exec_dir: PathBuf,
        project_dir: PathBuf,
        passthrough: Vec<String>,
        session_id: String,
    ) -> Self { /* ... */ }
}

impl<E: PromptExecutor> AgentSession for AutoModeRunner<E> {
    async fn run_turn(&mut self, prompt: &str) -> TurnResult<TurnOutput> {
        match self.executor.run_prompt(
            self.tool, &self.exec_dir, &self.project_dir,
            &self.passthrough, prompt,
        ) {
            Ok(ExecutionResult { exit_code, stdout, .. }) =>
                Ok(TurnOutput::from_text(stdout).with_exit_code(exit_code)),
            Err(e) => Err(TurnError::Exec(e.to_string())),
        }
    }

    fn session_id(&self) -> &str { &self.session_id }
}
```

Key rules:

- **`run_prompt` is called verbatim.** No shell, no `sh -c`, no string
  interpolation. A turn has no wall-clock limit and ends when the subprocess exits.
- **A ran-but-non-zero subprocess is `Ok`, NOT an error.** A non-zero exit code
  means the subprocess ran; it is carried back via `with_exit_code`. Only a
  failure to spawn / capture (the executor's own `Err`) becomes
  `TurnError::Exec`. This distinction is what preserves the crash-vs-complete
  semantics (see [Exit-code contract](#exit-code-contract)).
- `run_turn` is an `async fn` that calls the synchronous `run_prompt` directly.

---

## `AutoModeChannel`

`AutoModeChannel` owns the phase cursor, `AutoModeState`, completion detection
and verification, the work summary, instruction directories, logs, exit code
and `abort` reason.

It implements `Channel` (`#[async_trait]`, `Send`).

### Phase state machine

```
Clarify (turn 1, required)
   └─► Plan (turn 2, required)
         └─► for turn in 3..=max_turns:
               Execute (non-zero → warn + continue)
                  └─► Evaluate (non-zero → status="error", exit that code)
                        ├─ verified complete → status="completed", exit 0
                        ├─ "needs adjustment" → Adjust (required) → next turn
                        └─ otherwise → next turn
         (loop falls through) → status="stopped", exit 0
```

- **Required phases** are Clarify, Plan, and Adjust. A non-zero exit in a
  required phase terminates the run with `status="error"` (see
  [Required-turn failure semantics](#required-turn-failure-semantics)).
- **Execute** warns and continues on a non-zero exit.
- **Evaluate** returns its exit code and sets `status="error"` on a non-zero
  exit.

### `next_prompt` (LISTEN)

`next_prompt` calls the builder for the current phase
(`build_clarify_prompt`, `build_plan_prompt`, `build_execute_prompt`,
`build_evaluation_prompt`, `build_plan_adjustment_prompt`, all with
`philosophy_context()`):

- Returns `NextPrompt::Ready(prompt)` for Clarify, Plan, Execute, Evaluate, or
  Adjust as the cursor dictates.
- Returns `NextPrompt::Closed` once the run has reached a terminal state
  (completed, stopped, or error).
- **Never returns `NextPrompt::Idle`** — the executor is synchronous and serial,
  so there is always either a prompt to run or a closed run.

`next_prompt` does **not** decide the next phase; it only renders the prompt for
whatever phase the cursor already points at.

`next_prompt` processes appended instructions just before `build_execute_prompt`
so they reach the current turn. Waiting for `publish_output` would delay them
by one turn. See [Appended-instruction handling](#appended-instruction-handling).

### `publish_output` and the state machine

`publish_output(&out)` is where all decisions happen, because it is the only
point in the loop that receives a turn's result. For the phase that just ran it:

1. Reads `out.exit_code()` and `out.text()` (stdout).
2. Logs the command result as `<label> exit code: N (stdout X chars)`.
3. After a successful Evaluate command, `should_continue_loop` generates a
   work summary, detects completion signals and verifies the evaluation.
   It logs the score, verification status and any discrepancies.
4. Advances the phase cursor. On termination it sets the final status and
   closes the channel so `next_prompt` returns `Closed`.

Because the state machine advances the cursor here, the runner stays stateless
with respect to control flow.

### Terminal state and exit code

After `run_session_loop` returns, `run_auto_mode` checks `channel.abort()`
first. If it has no reason to abort, it reads `channel.exit_code()`.
Completed and stopped runs return zero. A failed Evaluate returns the
evaluation command's exit code.

### Required-turn failure semantics

A non-zero exit from Clarify, Plan or Adjust is a completed subprocess
with a failed result. The runner returns `Ok(TurnOutput)`. In
`publish_output`, `fail_required` sets the status to `error`, records the
phase label and exit code in the abort reason and closes the channel.
The session tracker records a crash. An Evaluate failure also sets
`error` but leaves `abort` empty, so the tracker records completion.

### Appended-instruction handling

Before each Execute prompt, the channel calls
`process_appended_instructions(&append_dir, &appended_dir)`. It reads each
Markdown file, applies `sanitize_injected_content` (50 KiB cap and pattern
filters), collects the text for the prompt and attempts to archive the file
from `append/` to `appended/` via `fs::rename`.
Sanitized instruction content is embedded as data only; it is never executed or
path-resolved.

---

## `run_auto_mode` wiring

The synchronous CLI entry point drives `run_session_loop` on a current-thread
Tokio runtime with `block_on`. The inner closure returns `Result<i32>`.
A loop error or an abort reason reaches the outer guard, which calls
`crash_session`. Otherwise the closure calls `complete_session` and returns
the channel's exit code. The CLI propagates a non-zero code with
`exit_error` so caller guards can release resources before process exit.

`--ui` returns `--ui is not yet supported in native Rust auto mode`.
`AutoModeTool::Amplifier` runs a single prompt and skips the loop.

> **Naming note:** the CLI's `AutoModeRunner` lives in
> `amplihack-cli/src/commands/auto_mode/` and implements `AgentSession`. It is
> **distinct from** the unrelated `AutoModeRunner` re-exported by
> `amplihack-launcher` (`amplihack-launcher/src/lib.rs`, from
> `auto_mode_coordinator`). The two are unrelated types that happen to share a
> name; the launcher's is not used by this LIVE path.

---

## Exit-code contract

| Outcome                         | Where decided        | Session tracker | Process exit |
| ------------------------------- | -------------------- | --------------- | ------------ |
| Objective verified complete     | Evaluate, `publish_output` | `complete_session` | `exit(0)` (returns `Ok`) |
| Max turns reached, no completion | loop fall-through    | `complete_session` | `exit(0)` (returns `Ok`) |
| Evaluate step exits non-zero    | Evaluate, `publish_output` (`abort` stays `None`) | `complete_session` | Evaluation code via `exit_error` |
| Required turn exits non-zero    | Clarify/Plan/Adjust, `publish_output` (`abort = Some`) | `crash_session` | inner closure returns `Err`; process exits non-zero |

---

## Loop behavior

- Clarify and Plan use turns 1 and 2. Execute and Evaluate share a turn.
  If an adjustment is requested, Adjust runs before the next Execute.
- `next_prompt` calls `update_turn` for Clarify, Plan, Execute and Adjust.
  It logs phase transitions. `publish_output` logs each command result.
- Completion requires both a verified result and a completion phrase in
  the evaluation. The channel logs `Objective achieved` or, on exhaustion,
  `Reached max turns without verified completion`.

---

## Configuration

| Flag / env                | Effect                                              |
| ------------------------- | --------------------------------------------------- |
| `--auto`                  | Enable the autonomous loop.                          |
| `--max-turns N`           | Execute and Evaluate run on turns 3 through N (default 10). |
| `--ui`                    | Reserved; currently returns "not yet supported".     |
| `--checkout-repo <repo>`  | Check out a repo for the session.        |
| `NODE_OPTIONS`            | Passed through to the subprocess (e.g. memory size). |

Appended instructions are read from the session's `append/` directory and
archived to `appended/` after sanitization.

---

## Examples

Examples of launching auto mode and adding instructions during a session:

```bash
# Basic auto mode (Copilot)
amplihack copilot --auto -- -p "add retry with backoff to the HTTP client"

# Claude with a higher turn cap
amplihack claude --auto --max-turns 20 -- -p "refactor the API module"

# Inject a mid-run instruction: drop a file into the session's append/ dir.
# It is sanitized, embedded in the next Execute prompt, then archived.
echo "Also update the CHANGELOG." \
  > .claude/runtime/logs/auto_copilot_<ts>/append/note.md
```

Programmatic composition (for tests or embedding) follows the generic pattern:

```rust
use amplihack_turn::run_session_loop;

let mut runner = AutoModeRunner::new(executor, tool, exec_dir, project_dir,
                                     passthrough, session_id);
let mut channel = AutoModeChannel::new(prompt, max_turns, /* dirs, state */)?;

let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
rt.block_on(run_session_loop(&mut runner, &mut channel))?;

// Required-turn failure surfaces via `abort()`; every other outcome via `exit_code()`.
if let Some(reason) = channel.abort() {
    anyhow::bail!("{reason}");
}
let exit_code = channel.exit_code();
```

---

## Testing

| Test                                        | Crate            | Pins                                             |
| ------------------------------------------- | ---------------- | ------------------------------------------------ |
| `turn_output_exit_code_it`                  | `amplihack-turn` | `from_text` → `None`; `with_exit_code` round-trip; `text()` returns the input |
| `agent_session_it`                          | `amplihack-turn` | `AgentSession` runner contract                   |
| `driver_loop_it`                            | `amplihack-turn` | `run_session_loop` ordering                      |
| `auto_mode/tests.rs`                        | `amplihack-cli`  | Per-phase prompt emission; cursor advance in `publish_output`; non-zero-Evaluate → exit path; required-turn non-zero → crash path; `sanitizes_appended_instructions_before_prompt` |
| `run_bails_and_marks_error_when_clarify_turn_fails` | `amplihack-cli` | Required-turn failure sets `abort = Some`, `status="error"` + non-zero exit |
| `evaluate_failure_completes_session_without_abort` | `amplihack-cli` | Evaluate non-zero leaves `abort = None`; `exit_code()` carries the code |
| `tests/auto_mode_prompt_delivery.rs`        | `amplihack-cli`  | Prompt-delivery integration                      |

Verification gates:

```bash
cargo build --workspace
cargo test -p amplihack-turn
cargo test -p amplihack-cli
cargo test -p amplihack-launcher
cargo clippy --workspace -- -D warnings
cargo fmt --check
```

---

## FAQ

**Why does the state machine live in `publish_output` instead of `next_prompt`?**
Because the loop is strictly `next_prompt → run_turn → publish_output`, and
`publish_output` is the only step that receives a turn's result. Deciding the
next phase requires that result (stdout + exit code), so the decision must live
there. `next_prompt` only renders the prompt for the phase the cursor already
points at.

**Why is a non-zero subprocess exit `Ok`, not a `TurnError`?**
Because the subprocess *ran*. `TurnError` is reserved for failing to spawn or
capture the process. Treating a ran-but-non-zero result as `Ok` (carrying the
code via `with_exit_code`) is what lets the channel apply the correct
per-phase policy — warn-and-continue for Execute, exit-with-code for Evaluate,
crash for required turns.

**Why `new_current_thread` and `block_on` instead of `#[tokio::main]`?**
`run_auto_mode` is a synchronous function called from a synchronous CLI context.
A current-thread runtime driven with `block_on` bridges into the async
`run_session_loop` without spawning a nested multi-thread runtime, which would
panic.

**How does `run_auto_mode` tell a required-turn failure apart from an Evaluate failure, when both set `status="error"`?**
Via `channel.abort()`. A required-turn failure sets `abort = Some(reason)`, so
`run_auto_mode` bails from its inner closure and the
`if result.is_err() { crash_session }` wrapper records a crash. An Evaluate
failure leaves `abort = None`, so `run_auto_mode` completes the session and
returns the evaluation code via `exit_error`. Only the required-turn
case crashes the session tracker.
