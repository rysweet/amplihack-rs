# GitHub Copilot CLI Integration with amplihack

## Overview

amplihack gives GitHub Copilot CLI its agents, skills, command docs, context
files and hooks. `amplihack copilot` stages them and starts Copilot.

## Table of Contents

- [What Is Staged](#what-is-staged)
- [Copilot CLI Transcript Support](#copilot-cli-transcript-support)
- [Hooks](#hooks)
- [Available Agents](#available-agents)
- [Available Skills](#available-skills)
- [Hooks and Automation](#hooks-and-automation)
- [Testing](#testing)
- [Troubleshooting](#troubleshooting)

## What Is Staged

The sources are under `~/.amplihack/.claude/`. amplihack copies their Markdown
files into the Copilot home:

| Destination                                       | Content                  |
| ------------------------------------------------- | ------------------------ |
| `~/.copilot/agents/amplihack/`                    | Agents, in one directory |
| `~/.copilot/skills/<name>/`                       | Skills                   |
| `~/.copilot/commands/amplihack/`                  | Command docs             |
| `~/.copilot/context/amplihack/`                   | Context files            |
| `~/.copilot/installed-plugins/amplihack@local/`   | The command plugin       |

The configured list selection decides which agents and skills are copied. You
do not need to write agents yourself.

Hook wrappers are staged separately, under `~/.copilot/.github/hooks/` and under
`.github/hooks/` in the launch directory, unless that is the amplihack-rs
checkout.

## Copilot CLI Transcript Support

The stop hook's power-steering check
(`crates/amplihack-hooks/src/stop/power_steering/`) reads transcript entries
that carry `role` and `content`, either at the top level or under `message`.
It has no parser for Copilot CLI `events.jsonl` records. It fails open: a
transcript in which it reads no messages is approved.

## Hooks

Each wrapper calls
`amplihack-hooks` with one or more subcommands:

| Wrapper              | Copilot event         |
| -------------------- | --------------------- |
| `session-start`      | `sessionStart`        |
| `user-prompt-submit` | `userPromptSubmitted` |
| `pre-tool-use`       | `preToolUse`          |
| `post-tool-use`      | `postToolUse`         |
| `pre-compact`        | `preCompact`          |
| `stop`               | `agentStop`           |
| `session-end`        | `sessionEnd`          |

See [hook specifications](hook-specifications.md) and
[configure hooks](../howto/configure-hooks.md).

## Available Agents

### Core Development Agents

| Agent            | Purpose                          | When to Use                             |
| ---------------- | -------------------------------- | --------------------------------------- |
| **architect**    | Solution design and architecture | Designing new features, system redesign |
| **builder**      | Code implementation from specs   | Implementing features, writing code     |
| **reviewer**     | Code review and quality checks   | Before commits, PR reviews              |
| **tester**       | Test generation and validation   | Writing tests, TDD                      |
| **optimizer**    | Performance improvements         | Bottleneck analysis, optimization       |
| **api-designer** | API contract design              | Designing APIs, defining interfaces     |

### Specialized Agents

| Agent                       | Purpose                   | When to Use                             |
| --------------------------- | ------------------------- | --------------------------------------- |
| **analyzer**                | Deep code analysis        | Understanding complex code, refactoring |
| **cleanup**                 | Code simplification       | Removing complexity, simplifying code   |
| **ambiguity**               | Requirement clarification | Unclear requirements, edge cases        |
| **fix-agent**               | Rapid error resolution    | Quick fixes, common error patterns      |
| **ci-diagnostic**           | CI failure diagnosis      | CI failures, build issues               |
| **pre-commit-diagnostic**   | Pre-commit hook issues    | Pre-commit failures, formatting issues  |
| **knowledge-archaeologist** | Deep investigation        | Understanding legacy code, research     |

### Workflow Agents

| Agent                    | Purpose                  | When to Use                                    |
| ------------------------ | ------------------------ | ---------------------------------------------- |
| **prompt-writer**        | Task clarification       | Clarifying requirements, defining scope        |
| **documentation-writer** | Documentation generation | Writing docs, API documentation                |
| **philosophy-guardian**  | Philosophy compliance    | Ensuring simplicity, catching over-engineering |
| **worktree-manager**     | Git worktree operations  | Managing multiple branches, parallel work      |

## Available Skills

### Development Skills

- **agent-sdk**: Comprehensive Agent SDK knowledge
- **code-philosophy**: Audits code for anti-patterns and architecture alignment
- **design-patterns-expert**: GoF design patterns
- **documentation-writing**: Clear documentation following Eight Rules
- **module-spec-generator**: Generates module specifications
- **goal-seeking-agent-pattern**: When to use autonomous agents

### Workflow Skills

- **default-workflow**: Standard development workflow
- **investigation-workflow**: Phased investigation workflow
- **cascade-workflow**: Graceful degradation patterns
- **n-version-workflow**: N-version programming
- **debate-workflow**: Multi-agent debate
- **consensus-voting**: Consensus decision making

### Domain Expert Skills

#### STEM Analysts

- **computer-scientist-analyst**: Computational complexity, algorithms
- **engineer-analyst**: Technical systems, first principles
- **physicist-analyst**: Physics-based analysis
- **chemist-analyst**: Chemistry lens analysis
- **biologist-analyst**: Biological systems analysis
- **cybersecurity-analyst**: Security, threat modeling

#### Social Science Analysts

- **economist-analyst**: Economic impact, incentives
- **psychologist-analyst**: Human behavior, UX
- **sociologist-analyst**: Social systems, culture
- **anthropologist-analyst**: Cultural analysis
- **political-scientist-analyst**: Governance, policy
- **historian-analyst**: Historical patterns, precedents

#### Humanities Analysts

- **philosopher-analyst**: Logic, ethics, reasoning
- **novelist-analyst**: Narrative analysis
- **poet-analyst**: Creative expression
- **journalist-analyst**: Fact-checking, investigation
- **lawyer-analyst**: Legal analysis, compliance
- **ethicist-analyst**: Moral reasoning, ethics

#### Specialized Analysts

- **futurist-analyst**: Scenario planning, trends
- **urban-planner-analyst**: System design, infrastructure
- **environmentalist-analyst**: Sustainability, ecology
- **epidemiologist-analyst**: Disease patterns, health
- **indigenous-leader-analyst**: Indigenous knowledge systems

### Collaboration Skills

- **email-drafter**: Professional email generation
- **meeting-synthesizer**: Meeting notes processing
- **session-learning**: Learning capture
- **mermaid-diagram-generator**: Architecture diagrams
- **learning-path-builder**: Technology onboarding
- **pm-architect**: Backlog, delegation, workstream tracking, and roadmap planning
- **storytelling-synthesizer**: Narrative generation

### Utility Skills

- **context_management**: Token monitoring, context optimization
- **skill-builder**: Creating new skills
- **mcp-manager**: MCP server configuration
- **test-gap-analyzer**: Test coverage analysis
- **reviewing-code**: Code and PR review

## Hooks and Automation

The wrappers amplihack stages are listed under [Hooks](#hooks).

### Hook Installation

```bash
# Using amplihack-rs
amplihack install

# Or configure hooks manually — see the howto guide:
# docs/howto/configure-hooks.md
```

## Testing

### Running Tests

```bash
# Run all tests (amplihack-rs)
cargo test

# Run specific test suite
cargo test --test integration

# Run with coverage
cargo llvm-cov
```

## Troubleshooting

### Common Issues

#### Hooks Not Executing

**Problem**: Copilot hooks don't run

**Solution**:

```bash
# Check hook permissions
ls -la ~/.copilot/.github/hooks/ .github/hooks/

# Make hooks executable
chmod +x ~/.copilot/.github/hooks/*

# Reinstall hooks
amplihack install
```

#### Copilot Not Finding Agents

**Problem**: GitHub Copilot doesn't recognise agents

**Solution**: start Copilot with `amplihack copilot`, which stages them again,
then check the files:

```bash
ls ~/.copilot/agents/amplihack/
ls ~/.copilot/skills/
```

Do not create `.github/agents/` for amplihack. A routed launch refuses a
workspace that contains it, because a repository agent can override the
configured model.

### Debug Mode

Enable debug logging:

```bash
# Enable debug for hooks
export AMPLIHACK_DEBUG=1
bash .github/hooks/session-start

# View logs
tail -f .claude/runtime/logs/debug.log
```

## Additional Resources

### Documentation

- **GitHub Copilot CLI**: <https://docs.github.com/en/copilot/github-copilot-in-the-cli>
- **MCP Servers**: <https://modelcontextprotocol.io/>
- **amplihack Philosophy**: [Philosophy](../concepts/philosophy.md)
- **amplihack Patterns**: [Patterns](../concepts/patterns.md)

### Support

- **Issues**: File issues in amplihack repository
- **Discussions**: Use GitHub Discussions
- **Documentation**: Check docs/ directory

### Contributing

See the project CONTRIBUTING guidelines for contribution details.
