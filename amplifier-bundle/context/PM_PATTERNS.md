# PM Architect Cognitive Offloading Patterns

## Overview

This document describes how PM Architect decomposes product management tasks into specialized agent-solvable units, reducing token pressure and enabling parallel execution.

## Core Principle

> "What can you decompose and break apart into smaller, useful units? Have amplihack help solve for and build agents for tackling those smaller units first."

Breaking large PM tasks into specialized agents provides:

- **Reduced cognitive load** on single agent
- **Reusable components** for future epics
- **Parallel execution** for faster analysis
- **Distributed token usage** across focused contexts

## Decomposition Patterns

### Pattern 1: Epic Planning Decomposition

When facing complex feature planning, decompose into specialized analysis tasks:

**Original Epic**: "Implement user authentication system"

**Decomposed Tasks**:

1. **user-research-agent**: Research user needs and expectations
2. **competitive-analysis-agent**: Analyze competitor authentication patterns
3. **technical-feasibility-agent**: Evaluate technical constraints and architecture
4. **business-value-agent**: Assess value proposition and ROI
5. **security-agent**: Security requirements and threat model
6. **ux-agent**: User experience and friction analysis

**Execution**: All tasks run in parallel, results synthesized into epic plan.

**Benefits**:

- Independent analyses can run concurrently
- Each agent focuses on specific domain expertise
- Token context optimized for specific analysis type
- Reusable agents for future epics

### Pattern 2: Backlog Refinement at Scale

When refining 100+ backlog items, create batch processor with status tracking:

**Original Task**: "Refine all 150 unrefined backlog items"

**Decomposition**:

1. **Create batch-processor agent** with iteration tracking
2. **Process first 10 items** to identify patterns
3. **Extract template** from first 10 (acceptance criteria structure, estimation heuristics)
4. **Apply template** to remaining 140 in parallel batches
5. **Review exceptions** (items that don't fit template)

**Implementation**: Use `amplihack batch` with state persistence

**Benefits**:

- Reduces 150 API calls to ~30 (template-based)
- Never loses progress (state file after each item)
- Identifies refinement patterns for future use
- Enables parallel batch processing

### Pattern 3: Multi-Workstream Coordination

When coordinating 5+ workstreams simultaneously:

**Original Task**: "Coordinate all active workstreams"

**Decomposition**:

1. **Workstream analyzer agents** (one per workstream) - check health, dependencies, progress
2. **Dependency mapper agent** - identify cross-workstream dependencies
3. **Conflict detector agent** - find resource or timing conflicts
4. **Capacity analyzer agent** - evaluate team capacity utilization
5. **Recommendation synthesizer** - combine findings into actionable recommendations

**Execution**: All workstream analyses run in parallel, synthesis sequential

**Implementation**: Use `amplihack coordinate --parallel`

**Benefits**:

- Concurrent analysis of five workstreams
- Independent analysis per workstream
- Comprehensive coordination view
- Scalable to enterprise-level projects

### Pattern 4: Decision Context Preservation

When maintaining PM context across sessions:

**Original Problem**: "Repeated clarification questions waste time"

**Decomposition**:

1. **Decision recorder** - captures decisions with rationale
2. **Stakeholder profiler** - builds preference profiles over time
3. **Context restorer** - loads relevant past decisions
4. **Pattern recognizer** - identifies recurring decision types

**Implementation**: Use `amplihack session-state` and `amplihack search-decisions`

**Benefits**:

- Fewer repeated questions
- Institutional memory across sessions
- Stakeholder preference learning
- Faster decision-making

### Pattern 5: Cross-Project Learning

When managing multiple projects:

**Original Task**: "Learn from past project decisions"

**Decomposition**:

1. **Decision searcher** - finds similar past decisions
2. **Pattern extractor** - identifies common rationale patterns
3. **Best practice curator** - documents successful approaches
4. **Anti-pattern detector** - flags previously failed approaches

**Implementation**: Use `amplihack search-decisions --patterns`

**Benefits**:

- Avoids repeating mistakes
- Reuses successful patterns
- Builds organizational knowledge
- Improves decision quality over time

## Agent Specialization Examples

### Specialized PM Agents to Create

Based on common PM task patterns, these specialized agents would be valuable:

#### stakeholder-preference-profiler

**Purpose**: Learn individual stakeholder priorities and communication preferences
**Inputs**: Stakeholder interactions, decision approvals, feedback patterns
**Outputs**: Preference profile, communication strategy, priority predictions

#### risk-assessment-agent

**Purpose**: Evaluate feature delivery risks systematically
**Inputs**: Feature scope, team capacity, technical dependencies, deadline
**Outputs**: Risk score, mitigation strategies, contingency plans

#### mvp-scope-optimizer

**Purpose**: Ruthlessly cut features to minimum viable scope
**Inputs**: Full feature spec, business goals, must-have criteria
**Outputs**: MVP scope, deferred features, validation plan

#### roadmap-dependency-mapper

**Purpose**: Identify cross-team and cross-feature dependencies
**Inputs**: Roadmap items, team structures, technical architecture
**Outputs**: Dependency graph, critical path, bottleneck identification

#### acceptance-criteria-generator

**Purpose**: Generate INVEST-compliant acceptance criteria
**Inputs**: User story, business context, technical constraints
**Outputs**: Testable acceptance criteria, edge cases, validation scenarios

## Integration with PM Architect Workflow

### When to Apply Decomposition

**Always decompose when**:

- Task involves 100+ items (batch processing)
- Multiple perspectives needed (parallel analysis)
- Cross-session context required (state management)
- Learning from past decisions (transcript search)

**Decompose conditionally when**:

- Task complexity exceeds single-agent token limit
- Parallel execution would provide significant speedup
- Specialized domain knowledge needed (security, UX, etc.)

### Execution Patterns

**Parallel Execution (Default)**:

```rust
// Example: Parallel epic analysis
use tokio::join;

let (user_research, competitive, technical, business) = join!(
    user_research_agent(&epic),
    competitive_analysis_agent(&epic),
    technical_feasibility_agent(&epic),
    business_value_agent(&epic),
);

let synthesis = synthesize_epic_plan(&[user_research, competitive, technical, business]);
```

**Sequential with Checkpoints**:

```rust
// Example: Batch processing with state
let mut processor = BatchProcessor::new("refine_backlog");

for item in &backlog_items {
    if processor.is_processed(&item.id) {
        continue; // Resume from checkpoint
    }

    let result = refine_item(item);
    processor.mark_processed(&item.id, &result); // Save after EACH item
}
```

**Hybrid (Parallel batches, Sequential synthesis)**:

```rust
// Example: Parallel workstream analysis
let workstream_analyses = join_all(
    workstreams.iter().map(|ws| analyze_workstream(ws))
).await;

// Sequential synthesis of findings
let conflicts = detect_conflicts(&workstream_analyses);
let recommendations = generate_recommendations(&workstream_analyses, &conflicts);
```

## Success Metrics

Compare backlog capacity, analysis time per feature, repeated questions,
token use and batch throughput with the same tasks run sequentially.
Check whether the next session can recover context and reuse decisions.
Track missed risks and stakeholder feedback alongside speed.

## Usage Examples

### Example 1: Large Backlog Refinement

```bash
# Initialize batch processor
amplihack batch --processor refine_backlog --batch-size 10

# Progress saved after each item - safe to interrupt
# Resume automatically from last checkpoint on restart
```

### Example 2: Multi-Workstream Coordination

```bash
# Analyze five workstreams in parallel
amplihack coordinate --parallel

# Output includes:
# - Individual workstream health analyses (parallel)
# - Synthesized coordination report
# - Conflict detection
# - Recommendations
```

### Example 3: Cross-Session Learning

```bash
# Search past authentication decisions
amplihack search-decisions --query "authentication"

# Restore full context from past session
amplihack search-decisions --restore 20251120_140530

# Analyze decision patterns across all projects
amplihack search-decisions --patterns
```

### Example 4: Session State Preservation

```bash
# Record decision
amplihack session-state update-decision \
  "Use OAuth 2.0 for authentication" \
  "Industry standard, extensive library support, meets security requirements"

# Track stakeholder preference
amplihack session-state track-preference \
  "Product Owner" \
  "Prefers simple UI over feature richness"

# View current state
amplihack session-state show
```

## Philosophy Alignment

### Ruthless Simplicity

- File-based state (no databases)
- Direct CLI commands (no frameworks)
- Simple decomposition rules
- Clear success metrics

### Modular Design

- Each agent is self-contained brick
- Well-defined inputs/outputs (studs)
- Regeneratable from specifications
- Independent testing

### Zero-BS Implementation

- All scripts work completely
- No stubs or placeholders
- Resumable batch processing
- Persistent state

## References

- **Source Specification**: `~/.amplihack/.claude/context/AMPLIFIER_PATTERNS_FOR_PM_ARCHITECT.md`
- **PM Architect Skill**: `~/.amplihack/.claude/skills/pm-architect/SKILL.md`
- **Amplifier Wisdom**: Microsoft Amplifier THIS_IS_THE_WAY.md patterns
- **Implementation Scripts**: `~/.amplihack/.claude/skills/pm-architect/scripts/`

---

**Remember**: Decomposition isn't about making things complicated—it's about making complex things manageable through specialization and parallelization.
