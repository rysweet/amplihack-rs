# Original Request Preservation

Ensures original user requirements are preserved and passed to all agents to prevent requirement loss during context compaction.

## Problem

Original user requests get lost during context compaction, leading to agents optimizing away explicit requirements.

## Solution

1. The `original_request` module extracts and preserves the user's requirements.
2. Include the requirements in ALL agent prompts.
3. Before compaction, `amplihack-hooks pre-compact` saves the request if needed and records the transcript path and byte count in `logs/compaction_metadata.jsonl`.
4. Check preservation at key steps.

## Agent Context Format

```markdown
## 🎯 ORIGINAL USER REQUEST - PRESERVE THESE REQUIREMENTS

**Target**: [User's stated goal]

**Requirements**: • [List user requirements]
**Constraints**: • [List user constraints]

**CRITICAL**: Do NOT optimize away explicit requirements.
```

## Key Rules

1. **Always include** original request context when invoking agents
2. **Never optimize away** explicit user requirements
3. **Validate preservation** at cleanup steps (6 & 14)
4. **Keep the transcript** if you need the full conversation. The hook leaves it in place.

## File Locations

```
crates/amplihack-hooks/src/original_request.rs
crates/amplihack-hooks/src/pre_compact/
<hook state root>/runtime/sessions/<session_key>/logs/ORIGINAL_REQUEST.md
```

The hook state root is `$AMPLIHACK_HOME` when that is an absolute path with no
`..` component and not a Git checkout (no `.git` directory, file or symlink at
its root), and `$HOME/.amplihack` otherwise. When `AMPLIHACK_HOME` names a
checkout, as it can under `recipe run -w <checkout>`, the file is under
`$HOME/.amplihack/runtime/`, not in the checkout. See the Hook State Root
Reference (`docs/reference/hook-state-root.md` in amplihack-rs).

## Golden Rule

**When in doubt, preserve the user's explicit requirements.**
