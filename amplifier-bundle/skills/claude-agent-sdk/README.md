# Claude Agent SDK Skill

Model IDs in these examples are configuration placeholders. Replace `<configured-model>` (and any primary/fallback variants) with models available to the selected provider and runtime; use the user’s configuration rather than a skill-defined default.

## Overview

Comprehensive skill providing Claude with deep knowledge of the Claude Agent SDK for building production-ready autonomous agents.

**Version**: 1.0.0
**Status**: Active

## What This Skill Provides

This skill enables Claude to:

- Guide users in building agents with the Claude Agent SDK
- Design tool architectures and implement custom tools
- Implement hooks for observability and validation
- Use MCP (Model Context Protocol) servers
- Apply production patterns for agent design
- Debug and optimize agent implementations
- Integrate SDK with existing systems like Amplihack

## File Structure

```
claude-agent-sdk/
├── SKILL.md                    # Main entry point
│   └── Core concepts, quick start, navigation guide
├── reference.md                # Complete API reference
│   └── Architecture, tools, hooks, permissions, MCP, skills
├── examples.md                 # Working code examples
│   └── Basic agents, tool implementations, hooks, advanced patterns
├── patterns.md                 # Production patterns
│   └── Agent loop patterns, context management, security, anti-patterns
└── drift-detection.md          # Update mechanism
    └── Drift detection strategy, update workflow, validation
```

## Activation

**Auto-activates** when user message contains:

- agent sdk
- claude agent
- sdk tools
- agent hooks
- mcp server
- subagent
- agent loop
- agent permissions
- agent skill

**Manual activation**:

```python
# In Claude Code conversations
@~/.amplihack/.claude/skills/claude-agent-sdk/SKILL.md
```

## Usage Patterns

### Quick Reference

Start with `SKILL.md` for:

- Overview and when to use Agent SDK
- Quick start guide
- Core concepts summary
- Common patterns
- Navigation to other files

### Deep Dive

Refer to supporting files for:

- `reference.md` - Complete API documentation
- `examples.md` - Working code examples
- `patterns.md` - Production best practices
- `drift-detection.md` - How to keep skill current

### Progressive Disclosure

The skill follows a progressive disclosure pattern:

1. SKILL.md provides complete working knowledge
2. Supporting files available when deeper knowledge needed
3. Claude references appropriate file based on user needs

## Source Documentation

This skill synthesizes information from 5 authoritative sources:

1. **Claude Agent SDK Overview** (docs.claude.com)
   - Official architecture and setup documentation
   - Core concepts and API reference

2. **Engineering Blog** (anthropic.com/engineering)
   - Agent loop patterns and design philosophy
   - Production insights from Anthropic team

3. **Skills Documentation** (docs.claude.com)
   - Skills system implementation guide
   - YAML format and activation logic

4. **Tutorial Repository** (github.com/kenneth-liao)
   - Practical examples and learning path
   - Real-world implementation patterns

5. **Medium Article** (Production Integration)
   - Integration strategies and common pitfalls
   - Advanced patterns and best practices

## Drift Detection

### What is Drift?

Drift occurs when source documentation changes but skill content remains stale, potentially causing Claude to provide outdated guidance.

### Detection Mechanism

Compare sources manually or use the example in [drift-detection.md](drift-detection.md).

- Content hashing (SHA-256) of all source URLs
- Version tracking in `.metadata/versions.json`
- Optional automation with the example script

### Running Drift Detection

Compare the tracked source URLs and metadata manually, then update both
the skill and metadata. The example script also supports `--update` to
refresh hashes and `--json` for automation.

### Recommended Schedule

- **Weekly**: Automated drift checks
- **Monthly**: Manual review even if no drift
- **On-demand**: After SDK version releases
- **User-reported**: When inconsistencies found

## Token Budget Compliance

| File               | Token budget |
| ------------------ | ------------ |
| SKILL.md           | 4,500        |
| reference.md       | 6,000        |
| examples.md        | 4,000        |
| patterns.md        | 3,500        |
| drift-detection.md | 2,000        |
| **Total**          | **20,000**   |

Token calculation: words × 1.3 (conservative estimate)

## Quality Assurance

### Validation Checklist

- [ ] All required sections present in each file
- [ ] Token budgets not exceeded
- [ ] Internal markdown links functional
- [ ] Code examples syntactically valid (Python)
- [ ] YAML frontmatter valid
- [ ] All 5 sources incorporated
- [ ] Drift detection mechanism implemented
- [ ] No contradictions between files

### Content Coverage

**SKILL.md**:

- ✓ Overview and when to use
- ✓ Quick start (Python & TypeScript)
- ✓ Core concepts (agent loop, context, tools, permissions, hooks)
- ✓ Common patterns
- ✓ Navigation guide
- ✓ Integration with Amplihack

**reference.md**:

- ✓ Architecture (agent loop internals)
- ✓ Setup & configuration (Python & TypeScript)
- ✓ Tools system (built-in catalog, custom creation)
- ✓ Permissions & security
- ✓ Hooks reference (all 4 types)
- ✓ Skills system
- ✓ MCP integration

**examples.md**:

- ✓ Basic agent examples
- ✓ Tool implementations (file ops, code exec, web search, DB, MCP)
- ✓ Hook implementations (logging, validation, rate limiting, cost tracking)
- ✓ Advanced patterns (subagents, search, verification, error recovery)
- ✓ Integration examples

**patterns.md**:

- ✓ Agent loop patterns (Gather, Act, Verify, Iterate)
- ✓ Context management (subagents, compaction, state, memory)
- ✓ Tool design (SRP, idempotency, error handling, composition)
- ✓ Security patterns (validation, permissions, sensitive data, audit)
- ✓ Performance (token budget, parallel, caching)
- ✓ Anti-patterns (god agent, context pollution, brittleness, over-engineering)

**drift-detection.md**:

- ✓ Drift detection strategy
- ✓ Detection implementation
- ✓ Update workflow (6 steps)
- ✓ Self-validation mechanisms

## Post-Deployment Setup

**IMPORTANT**: After deploying this skill, complete these setup steps:

### 1. Initialize Content Hashes (Required)

Create `.metadata/versions.json` with a `sources` array containing one
`{"url": "..."}` entry per source in `SKILL.md`. Record each source's
SHA-256 hash as `content_hash` or use the example script with `--update`.

### 2. Verify Dependencies

The drift detection script requires the `requests` library:

```bash
pip install requests
```

Or handle gracefully - the script provides clear error messages if missing.

### 3. Test Skill Activation

Verify the skill activates correctly:

```bash
# Query Claude with SDK keywords
echo "How do I use agent sdk tools?" | claude
```

The skill should auto-load and provide guidance from SKILL.md.

### 4. Weekly Drift Detection (Optional)

For automated checks, save the example script as `scripts/drift` in the
skill directory and install its dependencies in CI.

```yaml
# .github/workflows/drift-check.yml
name: Agent SDK Skill Drift Check

on:
  schedule:
    - cron: "0 0 * * 0" # Weekly on Sunday
  workflow_dispatch:

jobs:
  check-drift:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Check for drift
        run: |
          cd .claude/skills/claude-agent-sdk
          python scripts/drift
```

### Troubleshooting

**Issue**: "requests module not found"
**Solution**: `pip install requests` or install via requirements.txt

**Issue**: "Permission denied" when running the example directly
**Solution**: Make it executable with `chmod +x scripts/drift`.

**Issue**: Skill doesn't auto-activate
**Solution**: Verify YAML frontmatter in SKILL.md is valid and `auto_activate: true`

## Maintenance

### Update Workflow

When drift is detected:

1. **Verify Drift**: Compare hashes manually or run the example to identify changed sources
2. **Fetch Content**: Get updated documentation
3. **Analyze Changes**: Assess impact (minor, major, breaking)
4. **Update Files**: Modify affected skill files
5. **Validate**: Run self-validation checks
6. **Update Metadata**: Refresh the hashes manually or with `--update`, then increment the version.

### Version Numbering

- **Patch** (1.0.0 → 1.0.1): Minor documentation updates, bug fixes
- **Minor** (1.0.0 → 1.1.0): New SDK features, new patterns
- **Major** (1.0.0 → 2.0.0): Breaking API changes, restructuring

### Contributing

To improve this skill:

1. Identify gaps or inaccuracies
2. Reference authoritative sources
3. Update relevant files
4. Validate token budgets
5. Update version metadata
6. Document changes in version history

## Integration with Amplihack

This skill integrates with the Amplihack framework:

**Agent Creation**:

```python
# Use Agent SDK patterns in Amplihack specialized agents
from claude_agents import Agent

def create_specialized_agent():
    return Agent(
        model="<configured-model>",
        system="<amplihack_agent_role>",
        tools=[...],
        hooks=[AmplihackLoggingHook()]
    )
```

**MCP in Amplihack**:

```python
# Integrate MCP servers into Amplihack workflows
from claude_agents.mcp import MCPClient

mcp = MCPClient("npx", ["-y", "@modelcontextprotocol/server-filesystem"])
agent = Agent(mcp_clients=[mcp])
```

**Observability**:

```python
# Log agent actions to Amplihack runtime logs
class AmplihackLoggingHook(PreToolUseHook):
    async def execute(self, context):
        log_to_amplihack_runtime(...)
        return context
```

## Support

For questions or issues:

1. Check `SKILL.md` for quick reference
2. Review appropriate supporting file
3. Check `drift-detection.md` if information seems outdated
4. Consult source documentation URLs in `.metadata/versions.json`
5. Run drift detection to verify skill is current

## License

This skill synthesizes publicly available documentation from Anthropic and community sources. All original source material copyright © Anthropic and respective authors.

---

**Skill Version**: 1.0.0
**Maintained By**: Amplihack Framework
