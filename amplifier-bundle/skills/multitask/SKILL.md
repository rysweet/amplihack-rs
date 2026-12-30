---
name: multitask
description: |
  Execute multiple independent development tasks in parallel using subprocess isolation.
  Each task runs in its own clone with Recipe Runner enforcing workflow steps by default.
version: 1.0.0
auto_activates:
  - "parallel workstreams"
  - "multiple tasks in parallel"
  - "execute tasks simultaneously"
  - "parallel development work"
  - "run multiple features at once"
  - "launch parallel tasks"
---

# Multitask Skill

## Purpose

Execute multiple independent development tasks in parallel. Each workstream runs in an isolated clone with its own Recipe Runner process following code-enforced workflow steps.

**Key Advantage**: Uses Recipe Runner YAML recipes instead of prompt-based markdown workflows. recipe-runner-rs controls step execution, making it impossible to skip steps.

## Quick Start

### Inline Tasks

```
/multitask
- #123 (feat/add-auth): Implement user authentication
- #124 (feat/add-logging): Add structured logging
- #125 (feat/update-api): Update API endpoints
```

### JSON Config

Create `workstreams.json`:

```json
[
  {
    "issue": 123,
    "branch": "feat/add-auth",
    "description": "User authentication",
    "task": "Implement JWT-based authentication with login/logout endpoints",
    "recipe": "default-workflow"
  },
  {
    "issue": 124,
    "branch": "feat/add-logging",
    "description": "Structured logging",
    "task": "Add structured JSON logging across all API endpoints"
  }
]
```

Then: `/multitask workstreams.json`

## How It Works

```
User provides task list
        |
        v
For each task:
  1. Clone the default branch or reuse the saved directory
  2. Write context.json and launcher.sh for recipe mode
  3. Write run.sh to set the session environment and start the task
  4. Launch bash run.sh
        |
        v
Monitor workstreams every 10 seconds
        |
        v
Report issue numbers, outcomes and runtimes
```

### Why Recipe Runner?

| Aspect             | Classic (markdown)       | Recipe Runner (YAML)                    |
| ------------------ | ------------------------ | --------------------------------------- |
| Step ordering      | Prompt-based (skippable) | Code-enforced (recipe-runner-rs)        |
| Template variables | None                     | `{{task_description}}`, `{{repo_path}}` |
| Error handling     | Implicit                 | Fail-fast per step                      |
| Progress tracking  | Opaque                   | Step-by-step status                     |

### Critical Implementation Details

1. **Separate clones** avoid worktree symlinks that confuse nested Claude sessions.
2. **`--subprocess-safe`**: Classic mode passes this flag to skip staging/env updates, preventing concurrent write races on `~/.amplihack/.claude/`.
3. **Agent selection** follows the [delegate settings](reference.md#classic-mode-and-delegates).
4. **Child environment** is inherited. The wrapper sets the session tree and depth.

## Execution Modes

### Recipe Mode (Default)

The [launcher](reference.md#how-steps-execute) passes each task to
`amplihack recipe run` in a context file.

### Classic Mode

Falls back to single-session prompt-based execution with `--subprocess-safe`
to avoid concurrent staging races:

```bash
amplihack claude --subprocess-safe -- -p "@TASK.md Execute autonomously following the default-workflow skill/recipe."
```

The `--subprocess-safe` flag skips all staging/env updates so parallel
workstreams don't race on `~/.amplihack/.claude/`. The parent `amplihack`
process has already staged the framework files.

Use `--mode classic` when Recipe Runner is unavailable or for tasks that benefit from full session context.

## Available Recipes

Any recipe in `amplifier-bundle/recipes/` can be used per-workstream:

| Recipe                   | Steps | Best For                              |
| ------------------------ | ----- | ------------------------------------- |
| `default-workflow`       | 52    | Features, bugs, refactoring (default) |
| `investigation-workflow` | 23    | Research, codebase analysis           |
| `verification-workflow`  | 5     | Trivial changes, config updates       |
| `auto-workflow`          | 9     | Autonomous iteration until complete   |

Specify per-task: `"recipe": "investigation-workflow"` in JSON config.

## Monitoring

The examples assume the system temporary directory is `/tmp`.

```bash
# Watch all logs
tail -f /tmp/amplihack-workstreams/log-*.txt

# Check specific workstream
tail -f /tmp/amplihack-workstreams/log-123.txt

# Read saved workstream states
amplihack multitask status

# Final report
cat /tmp/amplihack-workstreams/REPORT.md
```

## When to Read Supporting Files

| Need                                   | File                   |
| -------------------------------------- | ---------------------- |
| Commands, config options, architecture | `reference.md`         |
| Timeout policies & lifecycle states    | `TIMEOUT_LIFECYCLE.md` |
| Real-world usage examples              | `examples.md`          |
| Native orchestrator behavior           | `reference.md`         |

## Disk Management & Cleanup

### Understanding Disk Usage

Allow space for each shallow clone and its build outputs.

**Locations:**

- `/tmp/amplihack-workstreams/ws-{issue}/` - Each workstream's working directory
- `/tmp/amplihack-workstreams/log-{issue}.txt` - Log files (kept separately)
- `/tmp/amplihack-workstreams/REPORT.md` - Final execution report

### When to Clean Up

**✅ SAFE to delete:**

- PR has been merged to main
- You've finished debugging/inspecting the workstream
- You need disk space for new workstreams
- All PRs from a multitask session are complete

**❌ NOT safe to delete:**

- PR is still under review
- PR has merge conflicts you need to resolve manually
- You might need to inspect the working directory for debugging
- Workstream failed and you haven't diagnosed the issue

### Manual Cleanup Commands

```bash
# Check disk usage first
du -sh /tmp/amplihack-workstreams/*

# Clean up specific workstream (after PR merged)
rm -rf /tmp/amplihack-workstreams/ws-123

# Clean up your run's workstreams whose PRs have merged, keeping the logs
amplihack multitask cleanup workstreams.json

# Check available disk space
df -h /tmp
```

### Automatic Cleanup (Native Command)

After merging PRs, use the native orchestrator cleanup path:

```bash
# Clean up all workstreams with merged PRs
amplihack multitask cleanup workstreams.json

# Dry run (show what would be deleted)
amplihack multitask cleanup --dry-run workstreams.json
```

The cleanup command:

- Checks each workstream's PR status using `gh` CLI
- Only deletes workstreams with `MERGED` status
- Preserves log files for historical reference
- Reports disk space freed

### Disk Space Monitoring

The orchestrator checks disk space before it launches workstreams, and stops
with an error when less than 5 GB is free:

```
Insufficient disk space: 4.2GB free, need 5GB minimum
```

Free space with `amplihack multitask cleanup`, or remove a folder of your own run by
its full path. The workstream folder is shared with other sessions.

**Rule of thumb:** Keep at least 20GB free for comfortable multi-workstream development.

### Preventing Disk Issues

1. **Before large multitask runs** (10+ workstreams):

   ```bash
   df -h /tmp  # Check available space
   amplihack multitask cleanup workstreams.json  # Clean your own merged workstreams
   ```

2. **After merging PRs**:

   ```bash
   amplihack multitask cleanup workstreams.json
   ```

3. **Monitor during execution**:
   ```bash
   watch -n 60 'du -sh /tmp/amplihack-workstreams && df -h /tmp'
   ```

## Troubleshooting

**Empty log files**: Check the saved state and confirm that `amplihack` is on the child’s PATH. The log captures standard output only.

**Recipe not found**: Ensure `amplifier-bundle/recipes/` exists in the cloned branch. The recipe discovery checks this directory first.

**Fallback**: If recipe mode fails, retry with `--mode classic` to use the prompt-based approach.

**Disk full during execution**: The orchestrator refuses to start below 5 GB free. If disk fills mid-execution, remove your own workstream folders by their full paths (after stopping them).
