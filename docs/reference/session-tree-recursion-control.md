# Session-tree recursion control

How amplihack bounds nested agent spawning, where that state lives, and what to do when
a run is refused. See `docs/spec/README.md` for the formal model and its limits.

Nesting is a supported capability. These controls exist to bound it, not to prevent it.

## Where the state lives

One JSON file per tree, under a **durable** directory:

```
$HOME/.amplihack/amplihack-session-trees/<tree_id>.json
```

Override with `AMPLIHACK_SESSION_TREE_DIR`. The root run pins its resolved value into
that variable for every descendant, so a whole tree agrees on one location instead of
each level re-deriving it.

All processes in a tree must share one store. `TMPDIR` changes for each nested
run and disappears at cleanup. `AMPLIHACK_HOME` can point to different
worktree bundles. Neither provides a stable tree location.

## The controls

| Variable | Default | Meaning |
|---|---|---|
| `AMPLIHACK_MAX_DEPTH` | `3`, or [`orchestrator.max_depth`](./user-config.md#orchestratormax_depth) | Requested recursion ceiling. May only **lower** the tree's sealed ceiling, never raise it. Clamped to `MAX_DEPTH_CEILING` (32). When unset, the configured `orchestrator.max_depth` is the request, under the same rules. |
| `AMPLIHACK_MAX_SESSIONS` | `10` | Concurrent active sessions per tree. |
| `AMPLIHACK_SESSION_DEPTH` | unset (root) | Current depth. Set by the runner for each child; not for callers to set. |
| `AMPLIHACK_TREE_ID` | generated | Tree identity. Set by the runner for each child. |
| `AMPLIHACK_SESSION_TREE_DIR` | `$HOME/.amplihack/...` | Where tree state lives. |

The root run **seals** the ceiling into the tree's state. Afterwards the environment may
lower it and cannot raise it. This matters because the environment belongs to the agent
being constrained. A retry with a higher `AMPLIHACK_MAX_DEPTH` must not
allow another level of recursion.

## When a run is refused

```
BLOCKED_TERMINAL orchestration_unavailable: depth 3 of max 3 …
This is a POLICY decision, not an infrastructure fault. Retrying, switching recipe,
or setting AMPLIHACK_MAX_DEPTH will NOT change it -- the ceiling is read from the
session-tree state and the environment may only lower it.
DO: complete this step inline and return your result.
```

Exit status **79**, distinct from `1`, so callers can tell a policy refusal from a fault.
Do not retry it. Complete the step inline.

To legitimately allow deeper nesting, raise the ceiling **on the root run**, before the
tree is sealed:

```bash
AMPLIHACK_MAX_DEPTH=5 amplihack recipe run <recipe> ...
```

To make a different root ceiling your default, set it once in the user config.
It applies only to new trees; a sealed tree keeps its ceiling:

```bash
amplihack config set orchestrator.max_depth 5
```

### "nested run at depth N has no sealed recursion ceiling"

The environment claims the run is nested, but no tree vouches for a ceiling. This is
refused rather than trusted, because trusting it is the bypass.

A stale `AMPLIHACK_SESSION_DEPTH` left in a shell by a killed run does **not** trigger
this: a depth claim is only acted on when corroborated by a tree id or by a live
orchestrator ancestor. Uncorroborated, it is treated as leftover state and a fresh tree
starts at depth 0. If you hit this and believe it is wrong, check for a stale
`AMPLIHACK_TREE_ID` naming a tree that no longer exists.

## Retention

The store is durable, so it needs an owner:

```bash
amplihack session-tree gc --older-than-days 7 --dry-run   # report
amplihack session-tree gc --older-than-days 7             # remove
```

Removes tree state and lock files whose last activity predates the window.
Run periodically because the tree store persists across runs.

## Mixed-version fleets

`TreeState.writer_version` records the build that sealed a tree. Builds that
store state under `TMPDIR` cannot share the tree, so mixed versions may
undercount sessions. A version mismatch logs a warning. Check `which -a
amplihack` for multiple installations.
