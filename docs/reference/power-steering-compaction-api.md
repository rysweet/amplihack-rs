# Power-Steering API

The re-enable prompt is implemented in `crates/amplihack-utils/src/power_steering.rs`.

## Crate location

```
amplihack_utils::power_steering
```

Workspace dependency:

```toml
amplihack-utils = { path = "crates/amplihack-utils" }
```

## Prompt API

### Constants

| Name              | Type   | Value | Notes                          |
|-------------------|--------|-------|--------------------------------|
| `TIMEOUT_SECONDS` | `u64`  | `30`  | Default Y/n response timeout.  |

### Types

```rust
pub enum ReEnableResult {
    Enabled,
    Disabled,
}

pub enum PowerSteeringError {
    RuntimeDir(worktree::WorktreeError),
    Io(std::io::Error),
}
```

### Functions

```rust
/// Prompt the user to re-enable power-steering if it is currently disabled.
///
/// Fail-open: any unexpected error returns `ReEnableResult::Enabled`.
pub fn prompt_re_enable_if_disabled(
    project_root: Option<&std::path::Path>,
) -> ReEnableResult;
```

Behavior summary:

- Resolves `<runtime-dir>/power-steering/.disabled` via
  `worktree::get_shared_runtime_dir`.
- If absent → returns `Enabled` immediately.
- If present and terminal is non-interactive → removes the marker and
  returns `Enabled`.
- If present and terminal is interactive → prints prompt, waits up to
  `TIMEOUT_SECONDS`, defaults to YES.

## See also

- [Power-Steering Re-enable Prompt](../concepts/power-steering-compaction.md)
- [Git Worktree Support](../concepts/worktree-support.md)
- `crates/amplihack-utils/src/power_steering.rs`
- `crates/amplihack-utils/src/worktree.rs`
