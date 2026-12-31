---
title: Understanding the LearningAgent Module Architecture
description: How LearningAgent tracks learning and evaluation in Rust.
review_schedule: quarterly
owner: goal-seeking
doc_type: explanation
related:
  - goal-seeking-agents.md
---

# Understanding the LearningAgent Module Architecture

`LearningAgent` in `crates/amplihack-agent-core/src/learning_agent.rs`
tracks the agent's configuration, phase, fact counts and turns. Callers
record what they store and retrieve. The counters do not perform memory
operations.

## Learning and evaluation

Both `begin_learning()` and `begin_evaluation()` require an idle agent.
Each starts its phase with a fresh turn count.

- During learning, `record_fact_stored()` increments the stored fact and
  turn counts. `end_learning()` returns the turns completed and the
  cumulative number of facts stored.
- During evaluation, `record_fact_retrieved()` increments the retrieval
  and turn counts. `end_evaluation()` reports the turn count as questions
  answered, together with the overall and per-level scores the caller supplies.

Ending either phase returns the agent to idle. `snapshot()` records the
phase, counters and timestamp. `reset()` clears the counters and snapshots
and returns the agent to idle.

## Related modules

The modules beside `learning_agent.rs` handle the content itself.

| Module | Responsibility |
| --- | --- |
| `learning_ingestion.rs` | Prepare content, source labels, temporal metadata and fact batches. |
| `intent.rs` | Classify input as content to store, a question, a task or unknown. |
| `memory_retrieval.rs` | Normalize search queries and connect the retriever to the memory backend. |
| `temporal_reasoning/` | Order transitions and interpret time references in questions. |
| `answer_synth/` | Choose retrieval strategies, synthesize answers and refine them when evidence is missing. |

See [Goal-Seeking Agents](goal-seeking-agents.md) for the broader system.
