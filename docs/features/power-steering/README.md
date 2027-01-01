# Power-Steering Overview

> [Home](../../index.md) > [Features](../README.md) > Power-Steering

Intelligent session completion verification that prevents incomplete work and ensures quality.

## What is Power-Steering?

Power-Steering is an intelligent guidance system that validates session completeness before allowing Claude to conclude work. Think of it as a checklist enforcer that catches common mistakes:

- ❌ Forgotten TODOs
- ❌ Untested code
- ❌ Missing documentation
- ❌ Workflow shortcuts
- ❌ Failing CI checks
- ❌ Incomplete PR descriptions

**Result**: Higher quality work, fewer review cycles, faster PR merges.

---

## Quick Start

Power steering is off without `.claude/tools/amplihack/.power_steering_config`.
To enable the check, create that file with `{"enabled": true}`. See
[Worktree Support](worktree-support.md) for overrides.

1. **View current configuration**:

   ```bash
   cat .claude/tools/amplihack/considerations.yaml
   ```

2. **Customize considerations**: See [Customization Guide](customization-guide.md)

3. **Configure merge preferences**: See [How-To: Merge Preferences](../../howto/power-steering-merge-preferences.md)

---

## How It Works

### 21 Considerations

Power-Steering checks 21 different aspects of your work across 6 categories:

| Category               | Checks | Example                            |
| ---------------------- | ------ | ---------------------------------- |
| **Session Completion** | 3      | TODOs complete, objectives met     |
| **Workflow Adherence** | 4      | DEFAULT_WORKFLOW followed          |
| **Code Quality**       | 4      | Zero-BS compliance, no shortcuts   |
| **Testing**            | 4      | Tests written and passing          |
| **PR Content**         | 3      | Description complete, no pollution |
| **CI/CD Status**       | 3      | Checks passing, PR mergeable       |

Each consideration is either:

- ✅ **Satisfied** - Check passed
- ⚠️ **Warning** - Advisory, doesn't block
- ❌ **Blocker** - Must fix before ending session

### Validation Flow

```
[Work Complete Request]
         |
         v
[Power-Steering Checker]
         |
         v
[21 Considerations Evaluated]
         |
    All Pass?
    /      \
  YES       NO
   |         |
   v         v
[Allow End] [Show Blockers]
            [Suggest Fixes]
```

---

## Key Features

### 🔄 Auto-Re-enable on Startup

At startup the CLI offers to remove the marker. Subprocess-safe mode
(`--subprocess-safe`) and `AMPLIHACK_SKIP_POWER_STEERING` each skip the
prompt. Copilot also enters this mode with `AMPLIHACK_NONINTERACTIVE=1`
or when any standard stream is not a terminal.

**Prompt behavior**:

- Appears only when Power-Steering is disabled via `.disabled` file
- Default answer: YES (re-enable)
- 30-second timeout (defaults to YES)
- The CLI checks `.claude/runtime/power-steering/.disabled` in the project

```
Power-Steering is currently disabled.
Would you like to re-enable it? [Y/n] (30s timeout, defaults to YES):
```

**Response options**:

- **YES** or timeout: Removes the `.disabled` file
- **NO**: Leaves the `.disabled` file in place

### 🎯 Preference Awareness

Power-Steering respects your USER_PREFERENCES.md settings, including the "NEVER Merge PRs Without Permission" preference.

**With preference active**:

- ✅ Stops at "PR ready + CI passing + awaiting approval"
- ✅ No pressure to auto-merge
- ✅ Respects manual review workflow

**Learn more**: [How-To: Configure Merge Preferences](../../howto/power-steering-merge-preferences.md)

### 📊 Evidence Collection

Every check collects evidence to justify its result:

```
❌ CI Status: Checks failing

Evidence:
- gh pr view output: CI checks still running
- Test suite: 3/15 tests failing
- Linter: 2 errors in src/main.py
```

### 🔧 Customizable

Modify considerations to match your workflow:

- Enable/disable specific checks
- Change severity levels (blocker ↔ warning)
- Add custom team-specific considerations

**See**: [Customization Guide](customization-guide.md)

### 🛡️ Fail-Open Design

If Power-Steering encounters errors, it defaults to safe behavior:

- File read errors → skip check (don't block)
- gh CLI errors → report as unsatisfied (require fix)
- Regex errors → fall back to standard behavior

**Principle**: Errors should never prevent valid work from completing.

---

## Benefits

### Developer Experience

**Without Power-Steering**:

```
Agent: I've completed the feature!
[Creates PR with failing tests]
[No documentation]
[TODOs left in code]
[Review cycle: 3 rounds]
```

**With Power-Steering**:

```
Agent: I believe I'm done.
Power-Steering: Wait, 3 blockers:
- 2 TODOs remain in src/main.py
- No tests written
- Documentation section incomplete

Agent: [Fixes blockers]
Power-Steering: All checks passed ✅
[Creates complete PR]
[Review cycle: 1 round]
```

---

## Configuration

### USER_PREFERENCES.md Integration

Power-Steering reads `.claude/context/USER_PREFERENCES.md` to respect your workflow preferences.

**Supported preferences**:

| Preference                     | Impact                                     |
| ------------------------------ | ------------------------------------------ |
| NEVER Merge Without Permission | Stops at "PR ready", doesn't require merge |
| Always Test Locally (Step 13)  | Enforces local testing requirement         |
| No Direct Commits to Main      | Validates PR workflow used                 |

**Add preferences**:

```markdown
### 2026-01-23 10:00:00

**NEVER Merge PRs Without Explicit Permission**

NEVER merge PRs or commit directly to main without explicit user permission.
Always create PRs and wait for approval.
```

Power-Steering automatically detects and respects these preferences.

### Consideration Categories

**1. Session Completion & Progress**

Ensures all planned work is complete:

- ✅ All TODOs resolved or tracked
- ✅ Session objectives met
- ✅ Documentation updated

**2. Workflow Process Adherence**

Validates process compliance:

- ✅ DEFAULT_WORKFLOW followed (if applicable)
- ✅ Investigation results documented
- ✅ All workflow steps completed

**3. Code Quality & Philosophy Compliance**

Enforces amplihack philosophy:

- ✅ Zero-BS implementation (no stubs)
- ✅ No shortcuts taken
- ✅ Code follows brick & studs pattern

**4. Testing & Local Validation**

Verifies quality assurance:

- ✅ Tests written (TDD approach)
- ✅ All tests passing
- ✅ Local testing completed (Step 13)
- ✅ Interactive validation done

**5. PR Content & Quality**

Ensures PR completeness:

- ✅ PR description is comprehensive
- ✅ No root-level pollution (.DS_Store, etc.)
- ✅ Related changes grouped properly

**6. CI/CD & Mergeability Status**

Validates deployment readiness:

- ✅ CI checks passing
- ✅ PR is mergeable (unless preference says otherwise)
- ✅ No rebase needed
- ✅ Pre-commit and CI checks aligned

---

## Advanced Usage

### Custom Considerations

Add team-specific checks to considerations.yaml:

```yaml
- id: security_review_completed
  category: Code Quality & Philosophy Compliance
  question: Has the security team reviewed this change?
  description: Ensures security team sign-off for sensitive changes
  severity: blocker
  checker: generic # Uses keyword matching
  enabled: true
```

**Learn more**: [Customization Guide](customization-guide.md)

### Temporarily Disabling Power-Steering

When Power-Steering blocks session completion, you can temporarily disable it:

```bash
# Run from the project root
mkdir -p .claude/runtime/power-steering
touch .claude/runtime/power-steering/.disabled
```

**What happens next**:

1. The stop hook skips blocker checks while the marker exists
2. Outside subprocess-safe mode, the next launch asks unless `AMPLIHACK_SKIP_POWER_STEERING` is set.
   ```
   Power-Steering is currently disabled.
   Would you like to re-enable it? [Y/n] (30s timeout, defaults to YES):
   ```
3. YES or timeout removes the marker. The configuration still applies.

**Worktree behavior**: Each git worktree tracks its own disabled state independently.

**To resume checking immediately**:

```bash
# Re-enable Power-Steering
rm .claude/runtime/power-steering/.disabled
```

**Learn more**: See [Power Steering Troubleshooting](troubleshooting.md)

### Conditional Checks

Some checks only apply in specific contexts:

- DEFAULT_WORKFLOW checks → only when workflow active
- Investigation checks → only during investigation sessions
- PR checks → only when PR exists

Power-Steering automatically detects context and enables/disables checks accordingly.

### Integration with Workflows

Power-Steering integrates seamlessly with amplihack workflows:

```markdown
# In the default-workflow skill/recipe

## Step 21: Session Completion

Power-Steering will now validate:

- All workflow steps completed
- Tests passing
- Documentation updated
- PR ready for review
```

When enabled, power steering runs from the stop hook.

---

## Troubleshooting

### Common Issues

**Problem**: Re-enable prompt not appearing on startup

**Solution**:

1. Verify `.disabled` file exists:
   ```bash
   ls -la .claude/runtime/power-steering/.disabled
   ```
2. Check that subprocess-safe mode is off and `AMPLIHACK_SKIP_POWER_STEERING` is unset.
3. Check that the CLI started in the project containing the marker.

**Problem**: Prompt times out too quickly

**Solution**: The 30-second timeout is hard-coded for safety (fail-open design). If you need more time, answer "n" and manually delete `.disabled` file when ready:

```bash
rm .claude/runtime/power-steering/.disabled
```

**Problem**: Power-Steering blocks session end with false positive

**Solution**:

1. Review evidence provided
2. Check if consideration is misconfigured
3. Temporarily disable consideration if needed
4. Report issue for investigation

**Problem**: Preference not detected

**Solution**:

1. Check USER_PREFERENCES.md format
2. Verify keywords present (see [Merge Preferences Guide](../../howto/power-steering-merge-preferences.md))
3. Restart Claude session

**Problem**: CI checks show as failing but they're passing

**Solution**:

```bash
# Verify gh CLI authenticated
gh auth status

# Check PR status manually
gh pr view --json statusCheckRollup

# Ensure CI actually finished running
```

**More troubleshooting**: See [Power-Steering Troubleshooting](troubleshooting.md)

---

## Architecture

### Components

The stop hook in `crates/amplihack-hooks/src/stop/power_steering/`
reads configuration and completion markers in `state.rs`. On repeated
stop attempts, `analysis.rs` reads the transcript and `decision.rs`
checks for unfinished tasks, incomplete answers and missing local test
evidence. The hook returns a continuation prompt when it finds blockers.

### State Management

The stop hook stores the stop count and completion marker in the session's
state directory. See [Power Steering Troubleshooting](troubleshooting.md)
for the location and how to recover an invalid counter.

---

## Best Practices

### For Users

1. **Trust the system**: If Power-Steering blocks, there's usually a good reason
2. **Review evidence**: Don't just fix blindly - understand what's incomplete
3. **Customize thoughtfully**: Too many blockers can be frustrating
4. **Set preferences**: Configure USER_PREFERENCES.md to match your workflow

### For Teams

1. **Standard considerations**: Start with defaults, customize gradually
2. **Team preferences**: Document team-wide preferences in onboarding
3. **Regular review**: Periodically review consideration effectiveness
4. **False positive tracking**: Track and fix false positive checks

### For Agents

1. **Don't fight it**: If Power-Steering blocks, fix the issues rather than arguing
2. **Collect evidence**: Include evidence in responses to show compliance
3. **Learn patterns**: Common blockers indicate areas for improvement
4. **Respect preferences**: Always honor user-configured preferences

---

## Related Documentation

### User Guides

- [How-To: Configure Merge Preferences](../../howto/power-steering-merge-preferences.md) - Set up merge approval workflow
- [Customization Guide](customization-guide.md) - Modify considerations
- [Troubleshooting](troubleshooting.md) - Fix common issues

### Technical References

- [Technical Reference: Merge Preferences](../../reference/power-steering-merge-preferences.md) - Developer documentation
- [Re-enable prompt](../../concepts/power-steering-compaction.md) - How startup handles the marker
- [API Reference](../../reference/power-steering-checker-api.md) - Complete API docs

### Related Features

- [AUTO_MODE](../../concepts/auto-mode.md) - Autonomous execution with Power-Steering
- [DEFAULT_WORKFLOW](../../concepts/default-workflow.md) - Structured development process

---

## FAQ

**Q: Can I disable Power-Steering completely?**

Yes. Set `"enabled": false` in `.claude/tools/amplihack/.power_steering_config` or set `AMPLIHACK_SKIP_POWER_STEERING`.

**Q: Does Power-Steering slow down sessions?**

A: Minimal impact (<2s for all checks). Network I/O (gh CLI) is the main overhead.

**Q: What if I disagree with a blocker?**

A: Review the evidence, customize the consideration if needed, or disable it temporarily. Provide feedback to improve detection logic.

**Q: Can agents override Power-Steering?**

A: No. Power-Steering is enforced at the system level. This is by design to prevent quality shortcuts.

---

## Support

- **Issues**: Check [Troubleshooting](troubleshooting.md) first
- **Bugs**: Report on [GitHub Issues](https://github.com/rysweet/amplihack-rs/issues) with `power-steering` label
- **Improvements**: Suggest new considerations or enhancements
- **Questions**: Ask in discussions or open an issue

---

**Ready to customize?** Head to [Customization Guide](customization-guide.md) to configure Power-Steering for your workflow.
