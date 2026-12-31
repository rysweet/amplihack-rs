# Formal Specifications as Prompt Language

TLA+ describes state transitions and invariants. Gherkin specifies observable behavior through examples. This guide explains how to choose a format for a prompt.

!!! note "Judgment call, not a rule"
English-only is the default. Formal specs earn their place when complexity warrants them. This is a design judgment — not a mandatory step.

## Choosing a prompt format

Use a single source of truth for each requirement. Repeating a formal constraint
in English can introduce a conflicting interpretation.

## When to Use What

```mermaid
flowchart TD
    REQ[New Requirement] --> Q1{Is the hard part<br/>'what must always/never be true'?}
    Q1 -->|Yes| TLA["Consider TLA+"]
    Q1 -->|No| Q2{Is the hard part<br/>'what does done look like'?}
    Q2 -->|Yes| GHK["Consider Gherkin"]
    Q2 -->|No| ENG["Use English-only"]

    TLA --> V1["Concurrent state, safety invariants,<br/>distributed protocols, state machines"]
    GHK --> V2["Multi-step behavior, multi-actor scenarios,<br/>business rules, acceptance criteria"]
    ENG --> V3["CRUD, UI components,<br/>simple transformations"]
```

### Consider TLA+ when

- Concurrent components with safety invariants (mutual exclusion, ordering, liveness)
- Distributed protocols (fan-out/merge, quorum, timeout handling)
- State machines with non-obvious valid transitions
- The requirement has "must never" or "must always" constraints

### Consider Gherkin when

- Complex multi-step behavioral requirements with many edge cases
- Multi-actor scenarios with specific acceptance criteria
- Business rules with combinatorial conditions
- Stakeholder validation is needed (Gherkin is human-readable)

### Use English-only when

- CRUD endpoints, UI components, simple data transformations
- No safety invariants or complex behavioral specs exist
- The requirement is straightforward and unambiguous

## Matching the specification to the task

Use TLA+ to model how a distributed request preserves the original question,
combines replies deterministically and surfaces missing shards. Check the
invariants under different event orderings.

For a recipe executor, Gherkin scenarios can express what a skipped step
returns, when a failed dependency blocks execution and which output reaches a
sub-recipe. Include a negative example to make each boundary explicit.

## Workflow Integration

Formal specifications integrate into the [Default Workflow](../concepts/default-workflow.md) at two points:

### Step 05: Research and Design

The architecture design step includes this guidance:

> For components with concurrent state or multiple actors modifying shared state, express key safety invariants as formal predicates. When designing complex behavioral requirements, consider whether Gherkin scenarios or TLA+ specs would clarify the design.

At this step, the [prompt-writer](#) agent uses a **tri-path judgment** to decide the specification language:

| Path                       | When                                                | Signal                                                          |
| -------------------------- | --------------------------------------------------- | --------------------------------------------------------------- |
| **English-only** (default) | Simple CRUD, sequential logic, internal utilities   | Neither question applies                                        |
| **Gherkin**                | Complex behaviors, multi-actor, acceptance criteria | "What does done look like?" is hard to express in English       |
| **TLA+**                   | Concurrent state, safety invariants, protocols      | "What must always/never be true?" is hard to express in English |

### Step 07: TDD Write Tests First

> When the design includes Gherkin scenarios or TLA+ formal predicates, use them as the primary source for test case derivation — they define the behavioral contract more precisely than English requirements.

Gherkin scenarios map directly to test cases. TLA+ invariants map to property assertions.

## Skills and Agents

### Skills (user-invocable)

| Skill                                                      | Invocation         | Purpose                                                                              |
| ---------------------------------------------------------- | ------------------ | ------------------------------------------------------------------------------------ |
| [Gherkin Expert](#) | `/gherkin-expert`  | Write Gherkin scenarios, review existing specs, translate requirements to BDD format |
| [TLA+ Expert](#)   | `/tla-plus-expert` | Write TLA+ specs, review specs, interpret TLC output, generate invariants            |

### Agents (delegated by other agents)

| Agent                                                                    | Type        | Role                                                                              |
| ------------------------------------------------------------------------ | ----------- | --------------------------------------------------------------------------------- |
| tla-plus-expert                                                          | Specialized | Writes TLA+ specs, model checking, applies Demirbas's 7 mental models             |
| [prompt-writer](#) | Specialized | Tri-path judgment: decides when to use English, Gherkin, or TLA+                  |

## Tutorial: Gherkin Expert in Practice

Here's how the gherkin-expert skill works in a typical development flow.

### Scenario: Adding a rate limiter

You're implementing a rate limiter with sliding window, burst allowance, and per-client quotas. The behavioral requirements are complex enough that English descriptions would be ambiguous.

**Step 1**: Invoke the skill to write scenarios.

```
/gherkin-expert write rate limiter with sliding window, burst allowance, and per-client quotas
```

The gherkin-expert skill produces a `.feature` file:

```gherkin
Feature: Rate Limiter
  Sliding window rate limiting with burst allowance and per-client quotas.

  Background:
    Given the rate limiter is configured with a window of 60 seconds
    And the default quota is 100 requests per window

  Scenario: Requests within quota are allowed
    Given client "alpha" has made 50 requests in the current window
    When client "alpha" sends a request
    Then the request is allowed
    And the remaining quota for "alpha" is 49

  Scenario: Requests exceeding quota are rejected
    Given client "alpha" has made 100 requests in the current window
    When client "alpha" sends a request
    Then the request is rejected with status 429
    And the response includes a Retry-After header

  Scenario: Burst allowance permits temporary spikes
    Given client "alpha" has a burst allowance of 20
    And client "alpha" has made 100 requests in the current window
    When client "alpha" sends a request
    Then the request is allowed
    And the burst remaining for "alpha" is 19

  Scenario: Sliding window expires old requests
    Given client "alpha" made 100 requests between 0s and 30s ago
    And 31 seconds have elapsed
    When client "alpha" sends a request
    Then the request is allowed
    And the remaining quota reflects only requests within the window

  Scenario: Per-client quotas override defaults
    Given client "beta" has a custom quota of 500 requests per window
    And client "beta" has made 200 requests in the current window
    When client "beta" sends a request
    Then the request is allowed
    And the remaining quota for "beta" is 299
```

**Step 2**: Use the `.feature` file as the prompt for code generation (step 05/07 of the workflow). The builder agent receives the Gherkin scenarios as its primary specification — no English description needed.

**Step 3**: The tester agent derives test cases directly from the scenarios. Each `Scenario:` becomes one or more test functions.

### Why this works

The Gherkin scenarios are unambiguous about:

- What "within quota" means (exact numbers)
- How burst allowance interacts with the base quota
- What the sliding window expiry behavior is
- That per-client quotas _override_ (not supplement) defaults

An English description of the same requirements would likely leave at least one of these interactions ambiguous.

## Tutorial: TLA+ Expert in Practice

Here's how the tla-plus-expert skill works, using the actual hive mind distributed retrieval system as the example.

### Scenario: Distributed retrieval with shard failures

You're building a system where a question is dispatched to multiple retrieval agents (shards), results are merged, and the response must handle partial failures. The hard part isn't any single component — it's the interactions: What happens when some shards fail? Can the system complete with partial results? Is the merge deterministic regardless of response order?

These are exactly the questions that English descriptions fumble but TLA+ makes precise.

**Step 1**: Invoke the skill to write the spec.

```
/tla-plus-expert write a TLA+ spec for distributed retrieval: a question is dispatched to N agents,
each returns facts or fails, results are merged deterministically, partial failures are allowed,
total failure (no responses) is a distinct state
```

Here is a simplified `.tla` specification for distributed retrieval.

```tla
---- MODULE DistributedRetrievalBestEffort ----
EXTENDS FiniteSets, Naturals, Sequences

CONSTANTS Agents, Questions, Facts, NullQuestion

VARIABLES
    activeAgents, originalQuestion, normalizedQuery,
    shardResults, respondedAgents, failedAgents,
    mergedResult, phase

\* Phase transitions: idle -> dispatch -> complete | failed -> idle
Init ==
    /\ activeAgents \in SUBSET Agents
    /\ activeAgents # {}
    /\ phase = "idle"

StartRequest(q, nq) ==
    /\ phase = "idle"
    /\ q \in Questions
    /\ phase' = "dispatch"

RecordShardSuccess(a, facts) ==
    /\ phase = "dispatch"
    /\ a \in activeAgents
    /\ a \notin respondedAgents        \* Each agent responds at most once
    /\ shardResults' = [shardResults EXCEPT ![a] = facts]
    /\ respondedAgents' = respondedAgents \cup {a}

RecordShardFailure(a) ==
    /\ phase = "dispatch"
    /\ a \in activeAgents
    /\ a \notin respondedAgents
    /\ failedAgents' = failedAgents \cup {a}
    /\ shardResults' = [shardResults EXCEPT ![a] = {}]  \* Failed = empty

\* Best-effort completion: allowed even with failures
CompleteRequest ==
    /\ phase = "dispatch"
    /\ activeAgents \subseteq (respondedAgents \cup failedAgents)
    /\ mergedResult' = CanonicalMerge       \* Deterministic merge
    /\ phase' = "complete"

\* Total failure: nobody responded at all
FailRequest ==
    /\ phase = "dispatch"
    /\ respondedAgents = {}
    /\ failedAgents = activeAgents
    /\ phase' = "failed"
```

**Step 2**: Define the invariants — the properties that must always hold.

This is where TLA+ earns its keep. These invariants are what English descriptions consistently miss:

```tla
\* The original question is never lost mid-request
OriginalQuestionPreserved ==
    phase \in {"dispatch", "complete", "failed"} =>
      originalQuestion # NullQuestion

\* Merged results come ONLY from actual responses, not garbage
MergedFactsComeFromResponses ==
    phase = "complete" =>
      SeqToSet(mergedResult) = UNION {shardResults[a] : a \in respondedAgents}

\* Same inputs produce same merge regardless of response order
DeterministicMerge ==
    phase = "complete" =>
      mergedResult = CanonicalizeSet(RespondedFactsSet)

\* Failed shards contribute nothing (not random data)
FailedShardsContributeNothing ==
    \A a \in failedAgents : shardResults[a] = {}

\* Total failure ONLY when nobody responded
FailOnlyWhenNoResponses ==
    phase = "failed" => respondedAgents = {}
```

**Step 3**: Model-check with TLC to verify the spec is consistent.

```bash
/tla-plus-expert verify DistributedRetrievalBestEffort.tla with 2 agents, 1 question, 2 facts
```

TLC explores all possible interleavings: agent A succeeds then B fails, B fails then A succeeds, both succeed, both fail, timeouts, etc. The actual experiment explored **5,927 states** with **0 invariant violations** across 7 invariants.

**Step 4**: Use the spec as the prompt for code generation.

Pass the `.tla` file as the primary specification.

### Why this works

The TLA+ spec makes five requirements explicit.

1. **"Each agent responds at most once"** — the `a \notin respondedAgents` guard. English descriptions rarely state this constraint explicitly, leading to code that doesn't deduplicate.

2. **"Failed shards contribute empty, not garbage"** — `shardResults' = [shardResults EXCEPT ![a] = {}]`. English says "handle failures" but doesn't specify what the failure contribution looks like in the data structure.

3. **"Merge is deterministic"** — `CanonicalizeSet` produces the same sequence regardless of response order. English says "merge results" but doesn't address ordering.

4. **"Total failure is distinct from partial success"** — separate `FailRequest` and `CompleteRequest` actions with different phase transitions. English descriptions often conflate these.

5. **"Completion requires all agents accounted for"** — `activeAgents \subseteq (respondedAgents \cup failedAgents)`. Without this, the system could "complete" while agents are still in flight.

### When TLC catches bugs you wouldn't

Run TLC on a bounded model to check whether different response orders can change the merged result.

## Reference

### External resources

- **[TLA+ Home Page](https://lamport.azurewebsites.net/tla/tla.html)** — Leslie Lamport's TLA+ resource site with learning materials, tools, and the TLA+ book
- **[TLA+ Tools (TLC, TLAPS, PlusCal)](https://github.com/tlaplus/tlaplus)** — open-source model checker, proof system, and algorithm language
- **[Learn TLA+](https://learntla.com/)** — interactive tutorial for getting started with TLA+ specifications
- **[Cucumber / Gherkin Documentation](https://cucumber.io/docs/gherkin/)** — official Gherkin language reference (Given/When/Then syntax)
- **[BDD Introduction (Cucumber)](https://cucumber.io/docs/bdd/)** — Behavior-Driven Development concepts and practices
- **[Gherkin Reference](https://cucumber.io/docs/gherkin/reference/)** — complete keyword reference for .feature files

### Project resources

- **PATTERNS.md**: The [Formal Specification as Prompt](../concepts/patterns.md) pattern contains the summary evidence table and domain guidance.

### Research

- [Demirbas, M. "Using TLA+ as a Design Accelerator"](https://muratbuffalo.blogspot.com/2024/03/using-tla-as-design-accelerator.html) — 8 industry case studies (AWS, MongoDB, Azure)
- [SysMoBench: LLM Evaluation for Formal System Modeling](https://arxiv.org/abs/2503.03204) — LLMs violate 41.9% of liveness properties vs 8.3% of safety properties; always validate with TLC
- [Use of Formal Methods at Amazon Web Services](https://lamport.azurewebsites.net/tla/formal-methods-amazon.pdf) — how TLA+ is used in production at AWS (DynamoDB, S3, EBS)
