# Auto Mode Permission Error - Troubleshooting

## Problem

When running `amplihack claude --auto`, you encounter:

```
option '--permission-mode <mode>' argument 'allow' is invalid
```

## Cause

Claude rejects `allow` as a value for `--permission-mode`.

## Solution

Remove `--permission-mode allow` from wrapper scripts and forwarded arguments.
Run auto mode only in a trusted worktree. Its launcher supplies permission flags
for unattended execution.

## Verify the launch

```bash
amplihack claude --auto -- -p "Create a hello world script"
```

Should work without permission errors.
