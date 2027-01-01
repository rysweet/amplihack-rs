# NUL-byte prompt sanitization in subprocess delivery

## Summary

The prompt-delivery boundary strips NUL (`0x00`) bytes from agent or bash-step output before delivery.
All other bytes are preserved exactly. A single embedded NUL — from a truncated
tool result, a binary blob accidentally echoed by a bash step, or an agent that
emitted control characters — is removed from the prompt so the child
process spawns normally and the workflow proceeds.

When stripping occurs, the helper emits a `tracing::warn!` recording **only the
count** of removed bytes. Prompt content is never logged.

## Behavior

| Input prompt        | Result                                            |
| ------------------- | ------------------------------------------------- |
| `"analyze the log"` | Delivered normally (zero-copy fast path)          |
| `"a\0b\0c"`         | Delivered as `"abc"`; `warn!` logs `removed = 2`  |

Normalization applies to stdin and private prompt files.

## Scope and non-goals

- **Only** the byte `0x00` is removed. No other characters — including shell
  metacharacters, newlines, or other control bytes — are altered.
- The executable-name NUL check in `agent_binary.rs` remains a **hard reject**.
  A NUL in a binary path is a genuine `execve` injection boundary, not workflow
  data.

## API

### `sanitize_prompt_nul`

A single source-of-truth helper in
`crates/amplihack-utils/src/prompt_delivery.rs`:

```rust
use std::borrow::Cow;

/// Strip NUL (`0x00`) bytes before sending the prompt to a child process
/// through a private file or stdin.
///
/// - Fast path: when the input contains no NUL byte, returns
///   [`Cow::Borrowed`] with zero allocation and zero copying — the common case.
/// - Slow path: when one or more NUL bytes are present, returns
///   [`Cow::Owned`] containing every non-NUL character in original order, and
///   emits a `tracing::warn!` recording only the count of removed bytes
///   (never the prompt content).
pub fn sanitize_prompt_nul(prompt: &str) -> Cow<'_, str>;
```

**Guarantees:**

1. Output contains no `0x00` byte.
2. Every non-NUL byte is preserved, in original order (order-preserving strip).
3. No prompt content is logged; the warning is count-only.
4. Idempotent: `sanitize_prompt_nul(sanitize_prompt_nul(x)) == sanitize_prompt_nul(x)`.

### `deliver`

`try_select_mode(requested, caps)` selects a channel independently of prompt size. `deliver` sanitizes the prompt before writing a private file. The caller sanitizes any stdin payload.

```rust
pub fn deliver(
    cmd: &mut Command,
    prompt: &str,
    requested: PromptDelivery,
    caps: &DeliveryCaps,
) -> std::io::Result<DeliveryHandle>;
```

### Stdin path

The caller builds an `Option<Vec<u8>>` only for `Stdin`. Both consumers normalize the payload before sending it.

- `crates/amplihack-orchestration/src/claude_process.rs`
- `crates/amplihack-launcher/src/prompt_delivery.rs`

```rust
let stdin_payload = (selected_mode == DeliveryMode::Stdin)
    .then(|| sanitize_prompt_nul(prompt).as_bytes().to_vec());
```

## Configuration

`AMPLIHACK_PROMPT_DELIVERY` accepts `auto`, `tempfile` and `stdin`. The legacy value `argv` warns and selects `auto`. See [Agent Prompt Channels Reference](../reference/agent-prompt-channels.md).

## Examples

### Helper — zero-copy fast path

```rust
use amplihack_utils::prompt_delivery::sanitize_prompt_nul;
use std::borrow::Cow;

// No NUL → borrowed, no allocation.
assert!(matches!(sanitize_prompt_nul("clean prompt"), Cow::Borrowed(_)));

// Contains NUL → owned, stripped, order preserved.
assert_eq!(sanitize_prompt_nul("x\0y\0"), "xy");
```

### Tool output containing a NUL

A bash step that emits a NUL (for example, `printf 'done\0'`) into a result that
becomes the next agent's prompt behaves as follows:

1. `deliver` (or the stdin payload builder) strips the NUL.
2. `tracing::warn!` logs `removed = 1`.
3. The downstream agent step spawns with the cleaned prompt.
4. The recipe completes instead of aborting.

## Testing

`crates/amplihack-utils/tests/prompt_delivery_downstream.rs` checks that stdin and private files preserve every non-NUL byte in order and the helper borrows clean input.

**Validation commands:**

```bash
cargo build -p amplihack-utils -p amplihack-orchestration -p amplihack-launcher
cargo test  -p amplihack-utils prompt_delivery
```

## Security considerations

- Logs record the removed-byte **count only** — never prompt bytes — because
  prompts may carry secrets or PII.
- The executable-name NUL rejection in `agent_binary.rs` stays strict.
- Temp files retain their `0600` permissions; the sanitized prompt is not
  persisted anywhere new.
- The zero-copy `Cow::Borrowed` fast path avoids extra in-memory copies of
  sensitive prompt data in the common (NUL-free) case.
