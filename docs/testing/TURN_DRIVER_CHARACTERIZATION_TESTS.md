# Turn-Driver Characterization Tests

## What this is

A [characterization test](https://en.wikipedia.org/wiki/Characterization_test)
suite (a.k.a. "golden master" / "pin-down tests") that captures the behavior the
two turn-driver loops exhibit *today*, exactly as-is — bugs, quirks, and all.
Its job is **not** to assert what the code *should* do; it is to fail loudly if a
future refactor changes what the code *currently* does.

The two loops under characterization are:

| Loop | Location | Drivers |
| ---- | -------- | ------- |
| **Signal in-process chat loop** | `crates/amplihack-cli/src/commands/signal/chat.rs` | `SignalChannel` and `SerialTurnDriver<CopilotTurnRunner>` |
| **Auto-mode loop** | `crates/amplihack-cli/src/commands/auto_mode/` | `AutoModeChannel` and `AutoModeRunner` |

All tests are hermetic: no real network, no real Signal group, no long-lived
child processes used as timers, and no `sleep`-as-synchronization. Timing is
driven through explicit seams (`Gate::evaluate_at`, `Gate::record_outbound_at`),
ordering through channels/atomics, and cross-process state through `tempfile`
paths. This makes them deterministic and safe to run in CI.

## The seven invariants

| ID | Invariant | Why it matters |
| -- | --------- | -------------- |
| **INV-1** | **Turn serialization** — at most one `copilot --session-id <same>` process runs at a time. | Two concurrent turns on the same session race the same session state and corrupt continuity. |
| **INV-2** | **Post-on-completion only on verified membership** — every outbound post re-checks group membership immediately before sending and withholds on anything other than an exact operator-only match. | Fail-closed prevents leaking work output to a group whose membership drifted. |
| **INV-3** | **Inbound gating fail-closed** — an inbound envelope becomes an instruction only if it passes *every* gate check; empty allowlist denies everything; errors/ambiguity deny. | Prevents command injection and re-ingesting the bot's own echoes. |
| **INV-4** | **Bounded turn queue evicts oldest at operator-configurable capacity** — the inbox holds at most `AMPLIHACK_SIGNAL_INBOX_CAPACITY` (default 32) instructions; overflow evicts the oldest. | Bounded memory / DoS mitigation under a flood of inbound messages. |
| **INV-5** | **Resume continuity** — successive turns reuse the *same* session id, and the prompt is passed as exactly one injection-safe argv element. | Continuity across turns; command-injection boundary. |
| **INV-6** | **No per-turn wall-clock timeout** — a turn runs to natural completion; nothing caps a single turn on elapsed time. | Long legitimate turns must not be killed mid-flight. |
| **INV-7** | **Auto mode stops at the turn limit** — a turn can finish before the loop checks its budget. | Predictable termination. |

## Coverage table (INV → test)

| INV | Coverage | Test(s) | File |
| --- | -------- | ------- | ---- |
| INV-1 | Pre-existing | `turn::turns_execute_one_at_a_time_per_session` (`SerialTurnDriver` + `MockRunner`) | `crates/amplihack-signal/tests/chat_it.rs` |
| INV-2 | Pre-existing | `membership::{exact_expected_set_is_verified_and_may_relay, query_error_is_unverified_and_refuses_relay, unexpected_extra_member_refuses_relay, missing_expected_member_refuses_relay}` | `crates/amplihack-signal/tests/chat_it.rs` |
| INV-2 | Pre-existing | `chat_membership_failclosed_it.rs` (parse/classify fail-closed, no member-number leakage) | `crates/amplihack-signal/tests/chat_membership_failclosed_it.rs` |
| INV-3 | Pre-existing | `gating::tests::{empty_allowlist_denies_everything, rejects_sender_not_on_allowlist, rejects_empty_body, rejects_message_for_other_group, rejects_non_group_message, rejects_non_primary_device_sync_echo, rejects_bot_own_linked_device_sync, rejects_sync_not_authored_by_account, suppresses_*_echo_within_ttl}` | `crates/amplihack-signal/src/gating.rs` |
| **INV-3** | **Added** | `characterization_inv3_inbound_gate_failclosed` (consolidated `fake_endpoint` anchor asserting deny-on-error/ambiguity, never fail-open, via `Gate::evaluate_at`) | `crates/amplihack-signal/tests/chat_it.rs` (`gating` mod) |
| **INV-4** | Queue | `default_capacity_*` checks configuration. `queue_evicts_oldest_at_capacity` checks overflow. | `crates/amplihack-signal/src/signal_channel.rs` and `crates/amplihack-signal/tests/signal_channel_it.rs` |
| **INV-5** | **Added** | `characterization_inv5_successive_turns_reuse_same_session_id` (successive `SerialTurnDriver::run_turn` calls emit the same `--session-id`; prompt is exactly one `-p` argv element even with shell metacharacters) | `crates/amplihack-signal/tests/chat_it.rs` (`turn` mod) |
| **INV-6** | **Added** | `characterization_inv6_turn_runs_to_completion_no_wallclock_cap` (a turn returns its output on natural completion with no per-turn elapsed-time cap in the driver) | `crates/amplihack-signal/tests/chat_it.rs` (`turn` mod) |
| **INV-7** | Turn budget | `channel_reaches_max_turns_and_stops_with_zero_exit` | `crates/amplihack-cli/src/commands/auto_mode/tests.rs` |

## Characterization tests

### `characterization_inv3_inbound_gate_failclosed`

Consolidated fail-closed anchor for the inbound gate. Uses the deterministic
`Gate::evaluate_at(envelope, now)` seam (fixed `Instant`s) so no wall-clock time
enters the assertion. Locks that the gate **denies** on every non-happy path
(wrong group, empty body, non-allowlisted sender, empty allowlist, sync from a
non-primary device, sync authored by a non-account number, and a recently-sent
outbound echo inside the TTL) and **only** accepts an exact, well-formed
operator instruction. The point is to pin the *deny-by-default* posture: any
future change that turns one of these denials into an accept must break this
test.

Placement: `crates/amplihack-signal/tests/chat_it.rs`, in the existing `gating`
module — no new `[[test]]` binary is registered.

### `default_capacity_*` and `queue_evicts_oldest_at_capacity` (INV-4)

The unit tests pass values directly to `SignalChannel::resolve_capacity` so
they can check the `AMPLIHACK_SIGNAL_INBOX_CAPACITY` policy without changing
the process environment. The integration test exercises queue eviction.

- a **valid** value is honored by `resolve_capacity()`;
- **invalid** values (`"0"`, `"  "`, `"not-a-number"`) fall back to
  `SignalChannel::DEFAULT_CAPACITY` (32) rather than disabling the queue,
  panicking, or going unbounded;
- at capacity, pushing another accepted prompt **evicts the oldest** pending
  prompt (with the operator warning log), bounding memory (`queue_evicts_oldest_at_capacity`).

Queue test location: `crates/amplihack-signal/tests/signal_channel_it.rs`.

### `characterization_inv5_successive_turns_reuse_same_session_id`

Drives `SerialTurnDriver` (bound to one pinned session id) over an injectable
`TurnRunner` mock that records the argv of every turn. Locks two things:

1. **Resume continuity** — turn *N* and turn *N+1* both carry the *same*
   `--session-id <uuid>`, so context is preserved across turns.
2. **Injection safety** — the prompt is always exactly **one** `-p` argv
   element, verbatim, even for adversarial inputs containing `;`, `&&`,
   `$(...)`, quotes, embedded newlines, and a leading `-`. It is never split or
   concatenated into a shell string.

A weak/tautological assertion here would silently allow a future
command-injection regression, so the test asserts single-argv containment with
explicit adversarial inputs. Placement:
`crates/amplihack-signal/tests/chat_it.rs`, `turn` module.

### `characterization_inv6_turn_runs_to_completion_no_wallclock_cap`

Locks that `SerialTurnDriver::run_turn` resolves with the runner's captured
output on natural completion and that the driver imposes **no** per-turn
wall-clock deadline: there is no `tokio::time::timeout` or elapsed-time cap
wrapping a single turn. Uses an injectable runner (channel-gated completion) so
the "long turn" is simulated deterministically rather than with a real sleep.
Placement: `crates/amplihack-signal/tests/chat_it.rs`, `turn` module.

### `channel_reaches_max_turns_and_stops_with_zero_exit`

The auto-mode channel stops at its configured turn limit and returns zero.
This checks the turn budget independently of the duration of any single turn.

## Running the suite

Signal tests require the `signal` feature. The auto-mode tests run in the default CLI build.

```bash
# Signal crate — INV-3/4/5/6 (feature-gated, hermetic loopback only)
cargo test -p amplihack-signal --features signal

# CLI crate — signal chat integration under the signal feature
cargo test -p amplihack-cli --features signal signal_chat_it

# CLI crate — INV-7
cargo test -p amplihack-cli channel_reaches_max_turns_and_stops_with_zero_exit
```

### Targeted single-test runs

```bash
cargo test -p amplihack-signal --features signal --test chat_it \
  characterization_inv3_inbound_gate_failclosed
cargo test -p amplihack-signal --features signal --test chat_it \
  characterization_inv5_successive_turns_reuse_same_session_id
cargo test -p amplihack-signal --features signal --test chat_it \
  characterization_inv6_turn_runs_to_completion_no_wallclock_cap
cargo test -p amplihack-signal --features signal --lib default_capacity_
cargo test -p amplihack-signal --features signal --test signal_channel_it queue_evicts_oldest_at_capacity
```

## Configuration reference

| Env var | Consumed by | Default | Behavior |
| ------- | ----------- | ------- | -------- |
| `AMPLIHACK_SIGNAL_INBOX_CAPACITY` | `SignalChannel::default_capacity()` → INV-4 | `32` (`SignalChannel::DEFAULT_CAPACITY`) | Positive integer sets the bounded turn-queue capacity. Zero, negative, non-numeric, or whitespace-only values fall back to the default (never unbounded, never disabled). |

For auto mode, `--max-turns` caps the number of turns. There is no per-turn
time limit. See [Auto Mode](../AUTO_MODE.md) for configuration.

## Related documents

- [`docs/SIGNAL_CHAT.md`](../SIGNAL_CHAT.md) — the `/signal` chat feature this
  loop drives.
- [`docs/signal-chat-hardening.md`](../signal-chat-hardening.md) — the security
  posture (fail-closed gating, injection safety) these tests lock.
- [`docs/AUTO_MODE.md`](../AUTO_MODE.md) and
  [`docs/AUTOMODE_SAFETY.md`](../AUTOMODE_SAFETY.md) — the auto-mode loop and its
  stop conditions (INV-7).
