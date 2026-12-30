# How to Troubleshoot Power Steering in Worktrees

Practical guide for fixing common Power Steering issues in git worktree environments.

## Quick Diagnosis

Run the built-in diagnostic command:

```bash
amplihack doctor
```

For a worktree-specific check, run this from the hook's working directory:

```bash
echo "=== Power Steering Worktree Diagnostic ==="

# Check if in git repo
if ! git rev-parse --git-dir >/dev/null 2>&1; then
    echo "✗ Not a git repository"; exit 1
fi
echo "✓ Git repository detected"

# Check worktree status
COMMON_DIR="$(git rev-parse --git-common-dir)"
GIT_DIR="$(git rev-parse --git-dir)"
COMMON_ABS="$(cd "$COMMON_DIR" && pwd)"
GIT_ABS="$(cd "$GIT_DIR" && pwd)"

if [ "$COMMON_ABS" != "$GIT_ABS" ]; then
    echo "Worktree: Yes"
else
    echo "Worktree: No"
fi
echo "Common dir: $COMMON_DIR"
echo "Git dir: $GIT_DIR"

for file in .claude/tools/amplihack/.power_steering_config \
            .claude/runtime/power-steering/.disabled; do
    if [ -f "$file" ]; then echo "Found $file"; else echo "Missing $file"; fi
done
echo ""
echo "=== Diagnostic Complete ==="
```

## Common Issues

### Issue: Counter Keeps Resetting

The Stop hook counts stop attempts per session. A new session starts with
its own `session_count`. The hook lets the first stop through and checks
later attempts for unfinished work. It does not promise approval after a
fixed number of attempts.

Check the session key and [state directory](#checking-shared-state-location)
before comparing counts across worktrees.

### Issue: .disabled File Not Working

Power Steering checks `.claude/runtime/power-steering/.disabled` relative
to the hook's working directory. A marker at the project root or under the
common Git directory has no effect. To disable it in this checkout:

```bash
mkdir -p .claude/runtime/power-steering
touch .claude/runtime/power-steering/.disabled
```

If stopping is still blocked, read the reason. Lock mode runs before Power
Steering and reflection can also block a stop.

### Issue: Different Behavior in Worktree vs Main Repo

Compare `.claude/tools/amplihack/.power_steering_config` in each working
directory. The hook skips Power Steering when that file is absent, when
`enabled` is false, or when `AMPLIHACK_SKIP_POWER_STEERING` is set.
Linked worktrees share Git metadata but can have different settings.

**Solution: Verify Worktree Setup**

```bash
# Check worktree is properly configured
git worktree list

# Verify worktree .git points to correct location
cat /path/to/worktree/.git
# Should show: gitdir: /path/to/main/.git/worktrees/<name>
```

## Checking Shared State Location

Check the session state root. A usable `AMPLIHACK_HOME` outside a Git
checkout takes precedence over `$HOME/.amplihack`. If it points to a Git
checkout, use `$HOME/.amplihack`. For example, with the default root and
a session key of `demo-1`:

```bash
STATE_DIR="$HOME/.amplihack/runtime/sessions/demo-1/power-steering"
echo "State directory: $STATE_DIR"
echo "Full path: $(cd "$STATE_DIR" 2>/dev/null && pwd || echo '(does not exist)')"

if [ -d "$STATE_DIR" ]; then
    echo ""
    echo "Contents:"
    ls -1 "$STATE_DIR"
fi
```

## Verifying Worktree Detection

Test if the current directory is a git worktree:

```bash
# Test worktree detection
COMMON_ABS="$(cd "$(git rev-parse --git-common-dir)" && pwd)"
GIT_ABS="$(cd "$(git rev-parse --git-dir)" && pwd)"
if [ "$COMMON_ABS" != "$GIT_ABS" ]; then
    echo "Is worktree: true"
else
    echo "Is worktree: false"
fi
echo "Common git dir: $COMMON_ABS"
```

## Reporting Issues

Include the worktree detection result, whether the configuration and marker
exist, and the Stop hook's reason. Omit private paths and transcript text.

## Related Documentation

- [Worktree Support](../concepts/worktree-support.md) - Conceptual overview of worktree support
- [Power Steering Compaction](../concepts/power-steering-compaction.md) - Power Steering compaction concepts
- [Power Steering Compaction API](../reference/power-steering-compaction-api.md) - API reference
- [Troubleshoot Worktree](troubleshoot-worktree.md) - General worktree troubleshooting
