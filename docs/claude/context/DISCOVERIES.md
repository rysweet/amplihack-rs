# DISCOVERIES.md

This file documents non-obvious problems, solutions, and patterns discovered during development. It serves as a living knowledge base.

## Table of Contents

- [Entry format](#entry-format-template)
- [Git conflict detection](#git-conflict-detection)
- [Session diagnostics](#session-diagnostics)
- [Argument passthrough](#argument-passthrough)
- [Socratic questioning](#socratic-questioning-pattern-for-knowledge-exploration)
- [Pattern applicability](#pattern-applicability-analysis-framework)
- [Parallel execution](#parallel-execution)
- [Expert agents](#expert-agent-creation-pattern-from-knowledge-bases)
- [Container port mismatches](#container-port-mismatches)
- [End-to-end testing](#mandatory-end-to-end-testing-pattern)
- [Workflow checkpoints](#workflow-checkpoints)

## Entry Format Template

```markdown
## [Brief Title] (YYYY-MM-DD)

### Problem

What challenge was encountered?

### Root Cause

Why did this happen?

### Solution

How was it resolved? Include code if relevant.

### Key Learnings

What insights should be remembered?
```

---

## Git conflict detection

A directory filter can miss files at the project root. A framework-generated
`.version` file and a user-edited context file need different treatment.
Classify files by purpose before warning about a conflict. Check root-level
metadata explicitly and protect user content even when the directory layout
changes. See the system metadata pattern in [PATTERNS.md](PATTERNS.md).

## Session diagnostics

- **Auto mode** lets an agent turn run to completion. A long turn alone
  does not mean the agent skipped a workflow step. Check the session log
  and [auto mode limits](../../AUTO_MODE.md).
- **Session classification** should account for the user's request.
  Troubleshooting can involve shell commands and documentation edits just
  like development. Look for investigation intent before inferring the task
  from tool use.
- **Transcript isolation** keeps one session's request and conversation
  separate from another's. A transcript can live under `~/.claude/projects/`,
  outside the working directory. Check which paths a reader accepts.
- **Duplicate hook output** can come from separate processes. Compare
  process IDs, timestamps and registrations before changing configuration.
  Keep the required `hooks` array around the command entries and make
  repeated executions safe.
- **Missing status line** can mean the configuration lacks a `statusLine`
  entry. Check the installed settings and the command path.
- **Missing behavior on a branch** can mean the branch lacks the feature.
  Check `git log HEAD...origin/main` before debugging its configuration.

**Process improvements**:

- Environment comparison should be step 1 in CI failure debugging
- Check merge conflicts before running any diagnostic tools
- Use parallel agent execution for faster diagnosis
- Create pre-flight checks before CI submission

## Argument passthrough

If a wrapped command starts interactively despite a supplied prompt,
check both parsing and construction of the final command. A wrapper may
expect its own flags before the arguments intended for the inner command.

### Prevention

- **Always test real deployment scenarios**: Don't rely only on local testing
  when tools have different deployment contexts
- **Document tool-specific syntax requirements**: Create clear examples for each
  supported execution mode
- **Test command building separately**: Unit test command construction logic
  independently from argument parsing
- **Integration testing**: Include UVX deployment testing in CI/CD pipeline
- **Clear error messages**: Provide better feedback when argument passthrough
  fails

### Pattern Recognition

**Trigger Signs of Command Structure Issues:**

- Arguments parsed correctly but command fails silently
- Tool works interactively but not with arguments
- Different behavior between direct execution and wrapper tools
- Integration tools requiring specific argument ordering

**Debugging Approach:** When argument passthrough fails:

1. Verify argument parsing is working (log parsed args)
2. Check command building logic (log generated command)
3. Test command manually to isolate syntax issues
4. Compare tool documentation for syntax differences

## Socratic Questioning Pattern for Knowledge Exploration

### Issue

Need effective method for generating deep, probing questions that challenge technical claims and surface hidden assumptions in knowledge-builder scenarios.

### Root Cause

Simple question generation often produces shallow inquiries that can be deflected or answered superficially. Effective Socratic questioning requires strategic multi-dimensional attack on claims combined with formal precision.

### Solution

**Three-Dimensional Question Attack Strategy**:

1. **Empirical Dimension**: Challenge with observable evidence and historical outcomes
   - Example: "Why do memory safety bugs persist despite 30 years of tool development?"
   - Grounds abstract claims in reality
   - Hard to dismiss as "merely theoretical"

2. **Computational Dimension**: Probe tractability and complexity
   - Example: "Does manual discipline require solving NP-complete problems in your head?"
   - Connects theory to practical cognitive limitations
   - Reveals fundamental constraints

3. **Formal Mathematical Dimension**: Demand precise relationships
   - Example: "Is the relationship bijective or a subset? What's lost?"
   - Forces rigorous thinking
   - Prevents vague equivalence claims

**Key Techniques**:

- Use formal language (bijective, NP-complete) to force precision
- Embed context within questions to prevent deflection
- Connect theoretical claims to observable outcomes
- Attack different aspects of claim simultaneously (cannot defend all fronts equally)

### Key Learnings

1. **Multi-dimensional attack is more effective than single-angle questioning** - Forces comprehensive defense
2. **Formal language prevents hand-waving** - "Bijective" demands precision that "similar" doesn't
3. **Empirical grounding matters** - Observable outcomes harder to dismiss than pure theory
4. **Question length/complexity tradeoff** - Longer questions with embedded context are acceptable for deep exploration
5. **Pattern is domain-agnostic** - Works for technical debates, philosophical claims, design decisions

### Usage Context

**When to Use**:

- Knowledge-builder agent scenarios requiring deep exploration
- Challenging technical or philosophical claims
- Surfacing hidden assumptions in design decisions
- Teaching critical thinking through guided inquiry

**When NOT to Use**:

- Simple factual questions (overkill)
- Time-sensitive decisions (too slow)
- Consensus-building conversations (too confrontational)

### Prevention

**To implement effectively**:

- Test the pattern in varied contexts
- Validate with knowledge-builder agent integration
- Refine based on actual usage feedback
- Consider adding to PATTERNS.md after sufficient validation

**Trigger Signs for Pattern Use**:

- User makes strong equivalence claim ("X is just Y")
- Need to explore assumptions systematically
- Goal is deep understanding, not quick answers
- Conversational context allows longer-form inquiry

---

## Pattern Applicability Analysis Framework

Use these questions before adopting a pattern from a different domain.
For example, defending against malicious nodes adds coordination costs
that independent implementations can avoid when the concern is honest mistakes.

### Pattern 1: Threat Model Precision Principle

**Core Insight**: Fault tolerance mechanisms are only effective when matched to correct threat model. Mismatched defenses add complexity without benefit.

**Decision Framework**:

1. Identify actual failure mode (what really breaks?)
2. Classify threat type: Honest mistakes vs Malicious intent
3. Match defense mechanism to threat type
4. Reject mechanisms designed for different threats

**Evidence**:

- PBZFT defends against Byzantine failures (malicious nodes) - not our threat
- N-Version defends against independent errors (honest mistakes) - our actual threat
- Voting defends against adversaries; expert review catches quality issues

**Anti-Pattern**: Applying "industry standard" solutions without verifying threat match

### Pattern 2: Voting vs Expert Judgment Selection Criteria

**Core Insight**: Voting and expert judgment serve fundamentally different purposes and produce different quality outcomes.

**When Voting Works**:

- Adversarial environment (can't trust individual nodes)
- Binary or simple discrete choices
- No objective quality metric available
- Consensus more valuable than correctness

**When Expert Judgment Works**:

- Cooperative environment (honest actors)
- Complex quality dimensions (code quality, architecture)
- Objective evaluation criteria exist
- Correctness more valuable than consensus

**Evidence**:

- Code quality has measurable dimensions (complexity, maintainability, correctness)
- Expert review provides detailed feedback ("Fix this specific issue")
- Voting provides only rejection ("This is wrong") without guidance

**Application**: Code review, architectural decisions, security audits all benefit from expert judgment over democratic voting.

### Pattern 3: Distributed Systems Pattern Applicability Test

**Core Insight**: Many distributed systems patterns don't apply to AI agent systems due to different coordination models and failure characteristics.

**Critical Differences**:

| Dimension     | Distributed Systems | AI Agent Systems        |
| ------------- | ------------------- | ----------------------- |
| Node Behavior | Can be malicious    | Honest but imperfect    |
| Failure Mode  | Byzantine faults    | Independent errors      |
| Coordination  | Explicit consensus  | Implicit through design |
| Communication | Messages, network   | Shared specifications   |
| Trust Model   | Zero-trust          | Cooperative             |

**Applicability Test Questions**:

1. Does pattern assume adversarial nodes? (Usually doesn't apply to AI)
2. Does pattern solve network partition issues? (AI agents share state)
3. Does pattern require message passing? (AI agents use shared context)
4. Does pattern optimize for communication cost? (AI has different cost model)

**Patterns That DO Apply to AI**:

- Load balancing (parallel agent execution)
- Caching (memoization, state management)
- Event-driven architecture (hooks, triggers)
- Circuit breakers (fallback strategies)

**Patterns That DON'T Apply to AI**:

- Byzantine consensus (PBZFT, blockchain)
- CAP theorem considerations (no network partitions)
- Gossip protocols (agents don't need eventual consistency)
- Quorum systems (voting inferior to expert review)

### Pattern 4: Complexity-Benefit Trade-off Quantification

**Core Insight**: Complex solutions must provide proportional benefit. Simple metrics reveal when complexity is unjustified.

**Quantification Framework**:

```
Complexity Cost = (Lines of Code) × (Conceptual Overhead) × (Integration Points)
Benefit Gain = (Problem Solved) × (Quality Improvement) × (Risk Reduction)

Justified Complexity: Benefit Gain / Complexity Cost > 3.0
```

**Red Flags for Unjustified Complexity**:

- Complexity ratio > 3x with no measurable benefit
- Solution requires understanding concepts not needed elsewhere
- Implementation needs extensive documentation to explain
- "Industry best practice" argument without context validation

### Pattern 5: Domain Appropriateness Check for "Best Practices"

**Core Insight**: Best practices from one domain can be anti-patterns in another. Always validate domain appropriateness before adopting.

**Validation Checklist**:

- Does this practice solve a problem that exists in MY domain?
- Does my domain have same threat model as source domain?
- Are constraints that drove this practice present in my system?
- What was original context that made this "best"?
- Has this been proven effective in contexts similar to mine?

**Common Cross-Domain Misapplications**:

- Microservices patterns → Monolithic apps (unnecessary distribution)
- Blockchain consensus → Database systems (unnecessary Byzantine tolerance)
- Military security → Consumer apps (disproportionate paranoia)
- Enterprise architecture → Startups (premature abstraction)

**Protection Strategy**:

1. Ask: "What problem does this solve in THAT domain?"
2. Verify: "Do I have that same problem?"
3. Question: "What are costs of importing this pattern?"
4. Consider: "Is there simpler solution that fits MY constraints?"

### Pattern 6: Diversity as Error Reduction Mechanism

**Core Insight**: Independent diverse implementations naturally reduce correlated errors without requiring voting or consensus mechanisms.

**How Diversity Works**:

- N diverse implementations of same specification
- Each has probability p of independent error
- Probability of same error in all N: p^N (exponential reduction)
- No voting required - diversity itself provides value

**Evidence**:

- PBZFT's voting adds complexity without increasing diversity benefit
- Expert review can select best implementation after diversity generation

**Application to AI Agents**:

```rust
# Generate diverse implementations
implementations = [
    agent1.generate(spec),
    agent2.generate(spec),
    agent3.generate(spec),
]

# Expert review selects best (not voting)
best = expert_reviewer.select_best(implementations, criteria)
```

**When Diversity Fails**:

- Specifications are ambiguous (correlated errors from misunderstanding)
- Common dependencies (same libraries, same bugs)
- Shared misconceptions (all agents trained on similar data)

### Meta-Pattern: Systematic Pattern Applicability Analysis

**Five-Phase Framework** for evaluating pattern adoption:

**Phase 1: Threat Model Match**

- Identify actual failure modes in target system
- Identify pattern's target failure modes
- Verify failure modes match
- If mismatch, REJECT pattern

**Phase 2: Mechanism Appropriateness**

- Does pattern use voting? (Usually wrong for quality assessment)
- Does pattern assume adversarial behavior? (Usually wrong for AI)
- Does pattern optimize for network communication? (Usually irrelevant for AI)
- Does pattern solve target domain's specific problem?

**Phase 3: Complexity Justification**

- Calculate complexity increase (lines, concepts, integration points)
- Measure benefit gain (error reduction, risk mitigation)
- Verify benefit/complexity ratio > 3.0
- If ratio < 3.0, seek simpler alternatives

**Phase 4: Domain Validation**

- Research pattern's origin domain
- Understand original context and constraints
- Verify target domain shares those characteristics
- Check for successful applications in similar domains

**Phase 5: Alternative Exploration**

- Brainstorm domain-native solutions
- Can simpler mechanisms achieve same benefits?
- What would "ruthless simplicity" approach look like?
- Can you get 80% of benefit with 20% of complexity?

### Key Learnings

1. **Threat model mismatch is primary source of inappropriate pattern adoption** - Always verify failure modes match before importing patterns
2. **Voting and expert judgment are not interchangeable** - Code quality requires expert review, not democratic voting
3. **Distributed systems patterns rarely map to AI systems** - Different trust models, coordination mechanisms, and failure characteristics
4. **Complexity must be proportionally justified** - 3:1 benefit-to-cost ratio minimum for adopting complex patterns
5. **Best practices are domain-specific** - What's "best" in blockchain may be anti-pattern for AI agents
6. **Diversity reduces errors without consensus overhead** - N-Version's power comes from diversity, not voting

### Prevention

**Before adopting any pattern from another domain:**

1. Run through five-phase applicability analysis
2. Verify threat model match as first step
3. Calculate complexity-to-benefit ratio
4. Question "industry best practice" claims
5. Explore domain-native alternatives
6. Default to ruthless simplicity unless complexity clearly justified

**Red Flags Requiring Deep Analysis**:

- Pattern from adversarial domain (blockchain, security) → cooperative domain (AI agents)
- Pattern optimizes for constraints not present in target (network latency, Byzantine nodes)
- Complexity increase > 3x without measurable benefit
- "Everyone uses this" without context-specific validation

### Integration with Existing Philosophy

This discovery strengthens and validates existing principles:

- **Ruthless Simplicity** (PHILOSOPHY.md): Complexity must justify existence
- **Zero-BS Implementation** (PHILOSOPHY.md): No solutions for non-existent problems
- **Question Everything** (PHILOSOPHY.md): Challenge "best practices" without validation
- **Necessity First** (PHILOSOPHY.md): "Do we actually need this right now?"

### Related Patterns

- Connects to "Ruthless Simplicity" (PHILOSOPHY.md)
- Enhances "Decision-Making Framework" (PHILOSOPHY.md)
- Validates "Question Everything" principle
- Extends pattern recognition capabilities

---

## Parallel execution

Give each independent change its own worktree. This keeps one branch's edits
out of another branch's tests. When branches diverge, inspect the commits
before integrating the changes and run checks again after resolving conflicts.

1. **Use Fix-Agent for Systematic Resolution**
   - Pattern-based conflict handling
   - Template-driven solutions
   - Quick mode for common issues
   - Diagnostic mode for complex problems

2. **Document Templates Before Mass Changes**
   - Create reusable message templates
   - Document fix patterns
   - Write workflow guides
   - Templates save time at scale

## Remember

- Document immediately while context is fresh
- Include specific error messages and stack traces
- Show actual code that fixed the problem
- Think about broader implications
- Update PATTERNS.md when a discovery becomes a reusable pattern

---

## Expert Agent Creation Pattern from Knowledge Bases

Use a focused knowledge base to teach the concepts needed for a task, such
as ownership in Rust or cluster deployment in Kubernetes.

### Pattern Components

**1. Focused Knowledge Base Structure**

```
.claude/data/{domain_name}/
├── Knowledge.md          # 7-10 core concepts with Q&A
├── KeyInfo.md           # Executive summary, learning path
└── HowToUseTheseFiles.md # Usage patterns, scenarios
```

**2. Knowledge Base Content**

- Q&A format (not documentation style)
- 2-3 practical code examples per concept
- Actionable, not theoretical
- Focused on specific use case (not 270 generic questions)

**3. Expert Agent Definition**

```markdown
---
description: {Domain} expert with...
knowledge_base: .claude/data/{domain_name}/
priority: high
---

# {Domain} Expert Agent

[References knowledge base, defines competencies, usage patterns]
```

Explain why each step matters and include runnable examples. Consider
promoting the pattern to PATTERNS.md if used three or more times.

## Container port mismatches

A running container may publish different ports from the ones in the local
configuration. Verify the mapping before diagnosing a failed connection.

### Pattern Recognition

**Trigger Signs of Port Mismatch Issues**:

- "Container found" but connection fails
- "Conflict" errors when creating containers
- Port numbers in error messages don't match expected ports
- Working in different directories with shared container

**Debugging Approach**:

1. Check if container actually exists (`docker ps`)
2. Check what ports container is actually using (`docker port <name>`)
3. Check what ports configuration expects (`.env`, config files)
4. Fix: Use actual ports, not configured ports

## Mandatory End-to-End Testing Pattern

### Problem

Code committed after unit tests and reviews but missing real user experience validation.

### Solution

**ALWAYS run toolchain-aware outside-in validation before committing**:

```bash
# Examples: choose based on the detected project/toolchain.
cargo run -- <user-command>
npm run <documented-script>
uv run <module-or-script>
go run ./cmd/<name> -- <user-command>
dotnet run --project <project> -- <user-command>
```

Use `uvx` only when validating a Python/uv-distributed CLI path is appropriate.
The goal is to verify package or binary execution, dependency resolution, actual
user workflow, error messages, and config updates without mandating one global
installer.

### Key Learnings

Testing hierarchy (all required):

1. Unit tests
2. Integration tests
3. Code reviews
4. **End-to-end user experience test** (MANDATORY BEFORE COMMIT)

---

### Why real inputs matter

Mocks can bypass object construction and deduplication. For example, inserting
an unhashable object into a set raises a `TypeError` even if tests using mocks
pass. Exercise the actual configuration with representative data. For a
dataclass used as a set member, use immutable, hashable fields such as tuples.

### Recommendation

**ENFORCE mandatory user testing** for ALL features:

- Test with `uvx --from git+...` (no local state)
- Try actual user workflows (no mocks)
- Verify error messages and UX
- Document test results in PR

## Workflow checkpoints

Models can read a STOP instruction as a request for permission or as an
internal validation step. For autonomous steps, state which action follows
a successful check. Keep required approvals explicit. Test guidance changes
with every target model before deployment.
