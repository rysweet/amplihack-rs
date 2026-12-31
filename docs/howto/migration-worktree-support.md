# Migration Guide: Power Steering Worktree Support

When moving to a linked worktree, check the Stop hook's configuration in
the directory where you launch the agent. Git metadata is shared, but the
hook reads project settings locally and keeps its counter per session.

## Do You Need to Migrate?

Check if you are affected:

```bash
# Are you using git worktrees?
git worktree list
```

For each checkout where you use Power Steering, verify the installation:

```bash
# Verify amplihack-rs is installed and working
amplihack --version

# Run the built-in diagnostic
amplihack doctor
```

## Check project settings

From the directory where the hook runs, inspect the two project files:

```bash
ls -l .claude/tools/amplihack/.power_steering_config \
      .claude/runtime/power-steering/.disabled
```

The hook needs a configuration file to enable Power Steering. Compare the
`enabled` setting with the original checkout. If you intentionally disabled
Power Steering there, create the marker in the new checkout too:

```bash
mkdir -p .claude/runtime/power-steering
touch .claude/runtime/power-steering/.disabled
```

A `.disabled` file at the worktree root or in the common Git directory
does not control the Stop hook. `AMPLIHACK_SKIP_POWER_STEERING` in the
hook environment also disables the check.

## Check session state

Leave the old checkout's counters alone. The hook stores `session_count`
under `<state root>/runtime/sessions/<session key>/power-steering/`. A new
session gets its own counter. The first stop passes without a Power Steering
block. Later stops can check the transcript for unfinished work.

## Getting Help

If you encounter migration issues:

1. Compare the project settings and the session keys in both worktrees.
2. **File issue**: [GitHub Issues](https://github.com/rysweet/amplihack-rs/issues)

## Related Documentation

- [Worktree Support](../concepts/worktree-support.md) - Feature overview
- [Troubleshoot Worktree](troubleshoot-worktree.md) - Fix common issues
