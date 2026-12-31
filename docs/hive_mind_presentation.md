# Distributed Hive Mind: Multi-Agent Memory Architecture

---

## Slide 1: Title Slide

### Distributed Hive Mind

#### Shared Memory for Multi-Agent Systems

**Amplihack Agent Framework**
Model: claude-sonnet-4-5-20250929

---

**Speaker Notes:**
Welcome. This presentation covers the distributed hive mind architecture -- a system for sharing memory across multiple AI agents. We will walk through the memory model from first principles: what a goal-seeking agent is, why it needs memory, how memory is structured, how agents share it, and what our evaluation results look like. All data points are from our 5000-turn evaluation suite running on Claude Sonnet 4.5.

---

## Slide 2: What is a Goal-Seeking Agent?

### What is a Goal-Seeking Agent?

- An autonomous agent that pursues objectives through iterative reasoning
- Follows the **OBSERVE -> ORIENT -> PERCEIVE -> REASON -> ACT -> LEARN** loop, driven by `run_iteration()`
- Uses LLM-powered reasoning to plan, execute actions, and synthesize answers
- Handles question complexity levels: L1 (Recall) through L12+ (Multi-hop synthesis)
- Actions include: read content, search memory, synthesize answers, calculate, code generation

```mermaid
graph LR
    OB["OBSERVE<br/>remember + recall context"] --> OR["ORIENT<br/>recall domain knowledge"]
    OR --> P["PERCEIVE<br/>combine observation + memory"]
    P --> R["REASON<br/>LLM decides action"]
    R --> A["ACT<br/>Execute action"]
    A --> L["LEARN<br/>Store outcome"]
    L --> OB
```

_Source: `crates/amplihack-agent-core/` — methods: `observe`, `orient`, `perceive`, `reason`, `act`, `learn`, `run_iteration`_

---

**Speaker Notes:**
A goal-seeking agent is not just an LLM call. It is an autonomous loop. The agent perceives its environment (a question, a document, context from memory), reasons about what to do next using an LLM, takes an action (search memory, read content, synthesize an answer), and then learns from the result by storing facts back into memory. This loop can iterate multiple times per task. The agent handles 12 complexity levels in our eval suite -- from simple recall (L1) to multi-hop reasoning across many facts (L12). The key insight is that the agent's intelligence is bounded by what it can remember between turns.

---

## Slide 3: Why Does it Need Memory?

### Why Does it Need Memory?

- **LLM context windows are finite** -- cannot hold 5000 turns of learning
- **Knowledge must persist** across sessions and tasks
- **Facts learned early** must be retrievable for questions asked later
- **Multi-step reasoning** requires connecting facts from different sources
- Without memory: agent forgets everything between turns, performance collapses

**The core loop with memory:**

1. **Learn**: Read content, extract facts, store in memory
2. **Answer**: Retrieve relevant facts from memory, synthesize with LLM

**Key constraint:** Memory quality directly determines answer quality

- Bad storage = facts never found
- Bad retrieval = wrong facts surface
- No memory = random guessing

---

**Speaker Notes:**
The reason memory is critical is simple: context windows are finite. Our eval has 5000 turns -- an agent first learns from content across thousands of turns, then is asked questions about that content. Without persistent memory, the agent would need to fit everything into a single context window, which is impossible at this scale. Memory is the bottleneck. If you store facts poorly, you cannot retrieve them. If your retrieval is imprecise, you get the wrong facts. And if the wrong facts go to the LLM, you get wrong answers. This is why we invested heavily in the memory architecture.

---

## Slide 4: Simple Memory + Semantic Search

### Simple Memory + Semantic Search

- **Simplest approach:** Store facts as text, retrieve by keyword match
- `ExperienceStore` with Kuzu backend -- stores experiences with context, outcome, confidence, tags
- Search: keyword matching against stored text fields
- Limitations:
  - Keyword search misses semantic equivalence ("car" vs "automobile")
  - No relationship tracking between facts
  - Flat structure -- no hierarchy or categorization

```mermaid
graph LR
    Q["Query: 'photosynthesis'"] --> KW["Keyword Match"]
    KW --> F1["Fact: Plants convert light to energy"]
    KW --> F2["Fact: Chlorophyll absorbs sunlight"]
    KW -.->|missed| F3["Fact: Green pigment in leaves<br/>(no keyword overlap)"]
```

- **MemoryRetriever** class: `search(query, limit, min_confidence)`
- Returns: experience_id, context, outcome, confidence, timestamp, tags

---

**Speaker Notes:**
The simplest memory approach is a flat store with keyword search. Our MemoryRetriever wraps an ExperienceStore backed by Kuzu (a graph database). You store a fact with context, an outcome string, a confidence score, and tags. You retrieve by text search. This works for simple cases but breaks down quickly. Keyword search cannot find "green pigment in leaves" when you search for "photosynthesis" -- there is no keyword overlap. This is where we need richer representations.

---

## Slide 5: Graph Memory

### Graph Memory

- **Knowledge as a graph**: Facts are nodes, relationships are edges
- `HierarchicalMemory` backed by Kuzu graph database
- **Node types:** KnowledgeNode with content, category, confidence, embedding
- **Edge types:** RELATED_TO, DERIVED_FROM, SIMILAR_TO (with similarity scores)
- **Subgraph retrieval:** `to_llm_context()` serializes a connected subgraph for the LLM

```mermaid
graph TD
    F1["Photosynthesis<br/>conf: 0.95"] -->|RELATED_TO| F2["Chlorophyll<br/>conf: 0.90"]
    F1 -->|RELATED_TO| F3["Light Energy<br/>conf: 0.88"]
    F2 -->|SIMILAR_TO<br/>sim: 0.82| F4["Green Pigment<br/>conf: 0.85"]
    F3 -->|DERIVED_FROM| F5["Solar Radiation<br/>conf: 0.92"]
```

- **Advantage over flat search:** Retrieving "photosynthesis" also pulls in connected facts about chlorophyll, light energy, and solar radiation via graph traversal
- **Similarity edges:** Automatically created when embedding cosine similarity exceeds threshold

---

**Speaker Notes:**
Graph memory addresses the keyword gap. Instead of isolated text entries, facts become nodes in a graph with typed edges: RELATED_TO connects topically related facts, SIMILAR_TO links semantically close facts using embedding cosine similarity, and DERIVED_FROM tracks provenance. When you retrieve "photosynthesis," graph traversal automatically pulls in connected facts about chlorophyll and light energy that keyword search would miss. The subgraph gets serialized into a format the LLM can consume. This is a significant improvement but still treats all facts the same way.

---

## Slide 6: Cognitive Psychology Memory Model (6 Types)

### Cognitive Psychology Memory Model (6 Types)

Modeled after human cognition -- different memory types for different purposes:

| Type            | Purpose                   | Properties                          | Example                        |
| --------------- | ------------------------- | ----------------------------------- | ------------------------------ |
| **Sensory**     | Raw input buffering       | TTL-based auto-expiry               | "User said: check the logs"    |
| **Working**     | Active task state         | 20-slot bounded capacity            | Current goal, constraints      |
| **Episodic**    | Autobiographical events   | Consolidatable, temporal index      | "Learned about DNA at turn 42" |
| **Semantic**    | Distilled facts/knowledge | Confidence scores, similarity edges | "DNA stores genetic info"      |
| **Procedural**  | Step-by-step procedures   | Usage count, prerequisites          | "To deploy: build, test, push" |
| **Prospective** | Future intentions         | Trigger conditions, status          | "When asked about X, recall Y" |

- Implemented in `CognitiveMemory` (amplihack-memory-lib)
- `CognitiveAdapter` provides backward-compatible interface
- Each type stored as distinct node type in Kuzu graph

---

**Speaker Notes:**
The 6-type cognitive memory model is inspired by human cognitive psychology. Sensory memory holds raw observations briefly -- like a buffer with auto-expiry. Working memory has bounded capacity (20 slots) for active task context -- your current goal, constraints, intermediate results. Episodic memory records events chronologically and can be consolidated (compressed) over time. Semantic memory stores distilled facts with confidence scores -- this is the primary store for learned knowledge. Procedural memory captures reusable step sequences. Prospective memory holds future-oriented trigger-action pairs: "when X happens, do Y." Each type maps to a distinct node type in the Kuzu graph database, with different retention and retrieval strategies.

---

## Slide 7: Hierarchical Memory Model

### Hierarchical Memory Model

```mermaid
graph TD
    subgraph "Sensory (volatile)"
        S1["Raw Input 1"]
        S2["Raw Input 2"]
        S3["Raw Input 3"]
    end

    subgraph "Working Memory (20 slots)"
        W1["Goal: Answer Q about DNA"]
        W2["Constraint: Use only stored facts"]
    end

    subgraph "Long-term Memory"
        subgraph "Episodic"
            E1["Turn 42: Read about genetics"]
            E2["Turn 100: Learned photosynthesis"]
        end
        subgraph "Semantic"
            SM1["DNA stores genetic info (0.95)"]
            SM2["RNA transcribes DNA (0.90)"]
        end
        subgraph "Procedural"
            P1["Multi-hop reasoning: search -> connect -> synthesize"]
        end
        subgraph "Prospective"
            PR1["If asked about genes, recall DNA facts"]
        end
    end

    S1 -.->|filter + classify| W1
    W1 -.->|consolidate| E1
    E1 -.->|distill| SM1
    SM1 -.->|generalize| P1
```

- **Flow:** Sensory -> Working -> Episodic -> Semantic -> Procedural
- **Consolidation:** Episodic memories compress into semantic facts over time
- **Working memory cleanup:** Auto-cleared on task completion

---

**Speaker Notes:**
The hierarchical model shows how information flows through the memory system. Raw input enters sensory memory, gets filtered and classified into working memory slots for the active task. After the task completes, episodic memories get consolidated -- multiple related episodes compress into distilled semantic facts. Over time, repeated patterns in semantic memory generalize into procedural knowledge. Prospective memory sits alongside, monitoring for trigger conditions. This hierarchy means the agent naturally focuses on recent, relevant information (working memory) while retaining distilled knowledge long-term (semantic + procedural). The working memory auto-cleanup prevents stale task context from polluting future reasoning.

---

## Slide 8: Other Models (Comparison)

### Memory Model Comparison

| Model                           | Pros                                            | Cons                                           | Best For                |
| ------------------------------- | ----------------------------------------------- | ---------------------------------------------- | ----------------------- |
| **Flat key-value**              | Simple, fast                                    | No relationships, keyword-only                 | Prototypes, < 100 facts |
| **Vector DB** (embeddings only) | Semantic search                                 | No structure, no reasoning about relationships | Similarity search       |
| **Knowledge graph**             | Rich relationships, traversal                   | Complex queries, schema overhead               | Structured domains      |
| **Cognitive 6-type** (ours)     | Psychologically grounded, multi-level retention | More complex storage/retrieval                 | Long-horizon agents     |
| **RAG (retrieve + generate)**   | Simple pipeline                                 | No persistent learning, stateless              | One-shot Q&A            |

**Our approach combines:**

- Graph storage (Kuzu) for relationships
- Embeddings for semantic similarity
- Cognitive types for appropriate retention policies
- Hierarchical retrieval with subgraph context

**Configuration precedence:** kwargs > env vars > YAML > defaults

---

**Speaker Notes:**
Here is how our approach compares to alternatives. Flat key-value stores are simple but miss relationships. Pure vector databases give you semantic search but no structure. Knowledge graphs provide rich relationships but require complex queries. Standard RAG is stateless -- it retrieves and generates but does not learn persistently. Our cognitive 6-type model combines the benefits: graph storage for relationships, embeddings for semantic similarity, and psychologically-grounded memory types for appropriate retention. Configuration follows a clean precedence: explicit kwargs override environment variables, which override YAML config, which overrides defaults.

---

## Slide 9: Storage of Memories (GraphStore Protocol)

### Storage of Memories (GraphStore Protocol)

**Protocol-driven design** -- four implementations, one interface:

```mermaid
graph TD
    P["GraphStore Protocol<br/>(runtime_checkable)"] --> K["KuzuGraphStore<br/>Kuzu graph DB<br/>Persistent, ACID"]
    P --> I["InMemoryGraphStore<br/>Python dicts<br/>Fast, volatile"]
    P --> D["DistributedGraphStore<br/>DHT-sharded<br/>Multi-agent"]
    P --> N["NetworkGraphStore<br/>Azure Service Bus<br/>Cross-machine"]
```

| Implementation          | Use Case                  | Persistence              | Scale                        |
| ----------------------- | ------------------------- | ------------------------ | ---------------------------- |
| `KuzuGraphStore`        | Single agent, persistent  | Disk (Kuzu DB)           | 1 agent                      |
| `InMemoryGraphStore`    | Testing, ephemeral        | RAM only                 | 1 process                    |
| `DistributedGraphStore` | Multi-agent, same process | RAM (sharded)            | 100s of agents               |
| `NetworkGraphStore`     | Multi-machine, production | Azure Service Bus + Kuzu | 100s of agents, multi-region |

**Protocol methods:** `ensure_table()`, `create_node()`, `query_nodes()`, `create_relationship()`, `query_relationships()`

**Schema per memory type:** Each of the 6 cognitive types has a dedicated schema (e.g., `SEMANTIC_SCHEMA`, `EPISODIC_SCHEMA`, `PROCEDURAL_SCHEMA`, `WORKING_SCHEMA`)

---

**Speaker Notes:**
The GraphStore protocol is the storage abstraction. It is a runtime-checkable Python Protocol with four implementations. KuzuGraphStore provides persistent, ACID-compliant storage for single agents using the Kuzu graph database. InMemoryGraphStore uses Python dicts for fast testing. DistributedGraphStore shards data across agents using a consistent hash ring -- this is the core of the hive mind. NetworkGraphStore extends distribution across machines using Azure Service Bus for event transport. All four implement the same protocol, so you can swap backends without changing agent code. Each cognitive memory type has its own schema definition.

---

## Slide 10: Recall / Retrieval

### Recall / Retrieval

**OODA Loop integration -- memory at every phase:**

```mermaid
graph LR
    O["OBSERVE<br/>remember() + recall()"] --> OR["ORIENT<br/>recall similar facts<br/>+ domain knowledge"]
    OR --> D["DECIDE<br/>LLM synthesis with<br/>retrieved context"]
    D --> A["ACT<br/>execute + remember()"]
```

**Retrieval pipeline:**

1. **Intent detection** -- classify question type (L1-L12) using LLM
2. **Query expansion** -- synonyms and related terms (optional)
3. **Multi-source search:**
   - Local memory (CognitiveAdapter.search)
   - Hive memory (HiveIntegrationMixin.\_search_hive)
   - Federated query (query_federated traverses the hive tree)
4. **Reranking** -- hybrid scoring: `semantic_similarity * 0.5 + confirmation_count * 0.3 + source_trust * 0.2`
5. **RRF merge** -- Reciprocal Rank Fusion combines keyword and confidence rankings
6. **Confidence gate** -- discard results below threshold
7. **Deduplication** -- content-hash dedup across local and hive results
8. **Context serialization** -- `to_llm_context()` formats subgraph for LLM

---

**Speaker Notes:**
Retrieval integrates with the OODA loop at every phase. Observe uses remember and recall. Orient pulls similar facts and domain knowledge. Decide feeds retrieved context to the LLM for synthesis. Act stores the result back. The pipeline itself is multi-stage: first detect the question intent and complexity level. Then optionally expand the query with synonyms. Then search both local memory and the shared hive. Results get reranked using hybrid scoring -- 50% semantic similarity, 30% confirmation count (how many agents confirmed the fact), and 20% source trust. RRF merge combines different ranking signals. A confidence gate discards low-quality results. Deduplication prevents the same fact from appearing twice. Finally, the relevant subgraph is serialized for the LLM.

---

## Slide 11: Single-Agent Memory

Use one `LearningAgent` with `CognitiveMemory` as a baseline. Keep the dataset
and grading method fixed across configurations. Median-of-three voting helps
reduce grading noise.

**Speaker Notes:**
Temporal questions can include contradictory facts. Check whether the agent
can identify the value that was valid at the time the question asks about.

---

## Slide 12: Shared Memory -- Motivations

### Shared Memory -- Motivations

**Why distribute memory across agents?**

1. **Specialization** -- agents can focus on domains (biology, history, math) while sharing knowledge
2. **Parallelism** -- 10 agents learn 10x faster than 1 agent
   - Single agent: **21.6 hours** for 5000 turns
   - 10 parallel workers: **2.4 hours** (9x speedup)
3. **Scale** -- some tasks exceed single-agent memory capacity
4. **Resilience** -- facts replicated across agents survive individual failures
5. **Collective intelligence** -- agents can confirm, contradict, or refine each other's facts

**The challenge:**

- How to partition knowledge without losing retrieval quality?
- How to query across agents without O(N) scan?
- How to handle contradictions between agents?
- How to avoid memory explosion with 100+ agents?

---

**Speaker Notes:**
The motivation for shared memory is fourfold. First, specialization: different agents can focus on different domains while sharing knowledge through the hive. Second, parallelism: with 10 parallel workers, we reduce learning time from 21.6 hours to 2.4 hours -- a 9x speedup. Third, scale: some knowledge bases exceed what a single agent can hold. Fourth, resilience: with replication, facts survive individual agent failures. But distribution introduces hard problems. How do you partition knowledge so the right facts are findable? How do you query without scanning every agent? How do you handle the same fact learned differently by two agents? And practically, how do you avoid crashing when 100 agents each try to open a Kuzu database that defaults to 80% of system RAM?

---

## Slide 13: Shared Memory Approaches

### Shared Memory Approaches

| Approach                            | Mechanism                                          | Trade-offs                                      |
| ----------------------------------- | -------------------------------------------------- | ----------------------------------------------- |
| **Centralized** (InMemoryHiveGraph) | All facts in one dict, all agents read/write       | Simple but O(F) memory, single point of failure |
| **Replicated** (CRDT + Gossip)      | Every agent holds a full copy, merge via ORSet/LWW | Consistent but O(F) per agent, does not scale   |
| **Sharded** (DistributedHiveGraph)  | DHT partitions facts, agents own keyspace ranges   | O(F/N) per agent, O(K) queries, scales          |
| **Federated** (tree of hives)       | Groups of agents with own DHT, root aggregates     | Hierarchical scale, cross-group sharing         |
| **Networked** (NetworkGraphStore)   | Azure Service Bus events, cross-machine            | Production-ready, multi-region                  |

```mermaid
graph LR
    A["Centralized<br/>All facts in memory<br/>Simple, does not scale"] --> B["Replicated<br/>CRDT merge<br/>Consistent, O(F)/agent"]
    B --> C["Sharded (DHT)<br/>O(F/N) per agent<br/>Scales to 100s"]
    C --> D["Federated<br/>Tree of hives<br/>Hierarchical scale"]
    D --> E["Networked<br/>Service Bus<br/>Multi-machine"]
```

---

**Speaker Notes:**
We explored five approaches on the spectrum from simple to production-scale. Centralized puts all facts in one dict -- simple but does not scale beyond 20 agents. Replicated uses CRDTs (ORSet for fact membership, LWW registers for trust scores) with gossip for consistency -- but every agent holds all facts, so it is still O(F) per agent. Sharded uses a consistent hash ring (DHT) to partition facts -- each agent holds O(F/N) of the total, and queries fan out to K agents instead of all N. Federated organizes agents into groups, each with its own DHT, with a root hive that aggregates high-confidence facts. Networked extends this across machines using Azure Service Bus. Each approach builds on the previous one.

---

## Slide 14: Hive Mind -- Architecture (DHT Diagram)

### Hive Mind -- Architecture

```mermaid
graph TB
    subgraph "Consistent Hash Ring (DHT)"
        direction LR
        R["Hash Ring<br/>64 virtual nodes per agent<br/>R=3 replication factor"]
    end

    subgraph "Agent Shards"
        A0["Agent 0<br/>Shard: ~50 facts<br/>Kuzu DB (256MB cap)"]
        A1["Agent 1<br/>Shard: ~48 facts<br/>Kuzu DB (256MB cap)"]
        A2["Agent 2<br/>Shard: ~52 facts<br/>Kuzu DB (256MB cap)"]
        AN["Agent N<br/>Shard: ~50 facts<br/>Kuzu DB (256MB cap)"]
    end

    subgraph "Gossip Layer"
        G["Bloom Filter Exchange<br/>1KB per 1000 facts @ 1% FP<br/>O(log N) convergence"]
    end

    R --> A0
    R --> A1
    R --> A2
    R --> AN
    A0 <-.->|gossip| A1
    A1 <-.->|gossip| A2
    A2 <-.->|gossip| AN

    subgraph "Federation"
        Root["Root Hive<br/>Aggregates confidence >= 0.9"]
        G0["Group 0<br/>5 agents, own DHT"]
        G1["Group 1<br/>5 agents, own DHT"]
        GN["Group N<br/>5 agents, own DHT"]

        Root --- G0
        Root --- G1
        Root --- GN
        G0 -.->|escalate| Root
        Root -.->|broadcast| G1
    end
```

**Key parameters:**

- **DHT:** Consistent hash ring, 64 virtual nodes per agent, R=3 replication
- **Gossip:** Bloom filter exchange, O(log N) convergence, 1KB/1000 facts; exchanges full graph nodes (not flat facts), preserving all metadata
- **Agent join:** Triggers full shard rebuild — existing agents redistribute facts to cover the new ring position
- **Kuzu fix:** Default 80% RAM + 8TB mmap per DB. Bounded to 256MB buffer pool + 1GB max per agent
- **Federation:** Facts with confidence >= 0.9 escalate to root, root broadcasts to all groups
- **Query:** Hash key terms -> fan-out to K shard owners -> RRF merge results

---

**Speaker Notes:**
This is the full architecture. The DHT uses a consistent hash ring with 64 virtual nodes per agent for even distribution. Each fact is replicated to R=3 agents for fault tolerance. The gossip layer uses bloom filters -- each agent maintains a compact bloom filter of its fact IDs. During gossip rounds, agents exchange bloom filters and pull missing facts from peers. Convergence is O(log N) rounds. The critical Kuzu fix: Kuzu defaults to 80% of system RAM plus 8TB mmap address space per database. With 100 agents, this immediately crashes. We bounded each agent to 256MB buffer pool and 1GB max database size. Federation organizes agents into groups of 5, each with its own DHT. High-confidence facts (>= 0.9) escalate to the root hive, which broadcasts them to all groups. Queries traverse the federation tree, collecting results from all groups and merging via Reciprocal Rank Fusion.

---

## Slide 15: Hive Assembly

### Hive Assembly

How a distributed hive bootstraps from zero agents to a fully operational shared-memory network:

```mermaid
sequenceDiagram
    participant C as Coordinator (amplihack-hive start)
    participant A0 as Agent 0
    participant A1 as Agent 1
    participant A2 as Agent 2
    participant SB as Azure Service Bus

    C->>A0: spawn container, AMPLIHACK_AGENT_NAME=agent-0
    A0->>A0: Memory.init() — KuzuGraphStore, local ring
    A0->>SB: subscribe(agent-0)
    A0-->>C: /tmp/.agent_ready

    C->>A1: spawn container, AMPLIHACK_AGENT_NAME=agent-1
    A1->>A1: Memory.init() — join DHT ring
    A1->>SB: subscribe(agent-1)
    A1->>A0: gossip HELLO — exchange bloom filters
    A0->>A1: shard transfer (ring rebalance)
    A1-->>C: /tmp/.agent_ready

    C->>A2: spawn container, AMPLIHACK_AGENT_NAME=agent-2
    A2->>A2: Memory.init() — join DHT ring
    A2->>SB: subscribe(agent-2)
    A2->>A0: gossip HELLO
    A2->>A1: gossip HELLO
    A0->>A2: shard transfer
    A1->>A2: shard transfer
    A2-->>C: /tmp/.agent_ready

    Note over A0,A2: Hive assembled — ring stable, shards balanced

    C->>SB: publish LEARN_CONTENT (feed_content.py)
    SB->>A0: deliver LEARN_CONTENT
    SB->>A1: deliver LEARN_CONTENT
    SB->>A2: deliver LEARN_CONTENT
    A0->>A0: memory.remember(content)
    A1->>A1: memory.remember(content)
    A2->>A2: memory.remember(content)
```

**Assembly phases:**

| Phase                    | Action                                                                          | Trigger                  |
| ------------------------ | ------------------------------------------------------------------------------- | ------------------------ |
| **1. Bootstrap**         | First agent initialises empty local DHT ring                                    | Container start          |
| **2. Join**              | New agent computes ring position, announces HELLO via gossip                    | Container start          |
| **3. Rebalance**         | Existing agents transfer shard ownership to newcomer                            | HELLO receipt            |
| **4. Convergence**       | Bloom filter exchange propagates knowledge of all shards                        | Gossip rounds (O(log N)) |
| **5. Ready**             | Agent writes `/tmp/.agent_ready` sentinel; coordinator proceeds                 | Ring stable              |
| **6. Content ingestion** | `feed_content.py` publishes LEARN_CONTENT events; all agents ingest in parallel | External feed            |

**Key invariants during assembly:**

- No facts are lost during rebalance — shard transfer is copy-then-delete, not move
- Agents that join mid-ingestion catch up via gossip within O(log N) rounds
- Service Bus topic subscription is created before the first gossip round completes

---

**Speaker Notes:**
Hive assembly follows a predictable six-phase sequence. The first agent starts alone and owns the entire hash ring. Each subsequent agent computes its ring position, sends HELLO gossip to peers, and triggers a shard rebalance — existing agents hand off ownership of the keyspace range that the newcomer now covers. Bloom filter exchange lets agents discover which facts they are missing and pull them from peers. Once an agent's ring view stabilises, it writes the ready sentinel that the coordinator waits for before sending the next container start. Content ingestion begins immediately after all agents are ready: `feed_content.py` sends LEARN_CONTENT events to the Service Bus topic, and all subscribed agents ingest them in parallel — achieving N-way learning speedup with zero coordination overhead during the ingestion phase itself.

---

## Slide 16: Memory Evaluations -- Approach

### Memory Evaluations -- Approach

**Eval suite:** 5000-turn long-horizon memory evaluation

**Structure:**

1. **Learning phase:** Agent reads content and extracts facts (thousands of turns)
2. **Question phase:** Agent answers questions at levels L1-L12
3. **Scoring:** Exact-match + semantic similarity grading

Compare the same questions with one agent and with multiple agents. Repeat
each run to measure the effect of routing on score variance.

---

## Slide 17: Interpreting evaluation results

- Compare median scores by category.
- Inspect which agents received each query and which shards returned facts.
- Separate missing evidence from a failure to merge correct answers.

---

## Slide 18: Hive Mind -- Behaviors and Skills

### Hive Mind -- Behaviors and Skills

**Fact Lifecycle:**

- **Promote:** Agent extracts fact -> quality gate -> store in local shard -> replicate via DHT
- **Contradict:** Jaccard overlap > 0.4 + same concept = potential contradiction
- **Confirm:** CONFIRMED_BY edges boost fact score in hybrid reranking
- **Retract:** Fact status set to "retracted", CRDT ORSet propagates removal
- **Decay:** Confidence decays over time via TTL (configurable decay rate)
- **GC:** Garbage collection removes expired facts

**Agent Trust:**

- Each agent has a trust score (0.0 - 2.0, default 1.0)
- Trust propagated via LWW (Last-Writer-Wins) CRDT registers
- Source trust contributes 20% of hybrid reranking score

**Quality Gate:**

- `score_content_quality(fact, context)` filters low-quality facts before promotion
- Configurable threshold (default from `DEFAULT_QUALITY_THRESHOLD`)

**Query Expansion:**

- Optional synonym and related-term expansion before search
- `expand_query(query)` adds terms to improve recall

---

**Speaker Notes:**
The hive mind supports a full fact lifecycle. Facts enter through promotion -- the agent extracts a fact, it passes a quality gate, gets stored locally, and replicates via the DHT. Contradictions are detected using Jaccard word overlap: if two facts share the same concept and have more than 40% word overlap with different content, they are flagged. Confirmations are tracked via CONFIRMED_BY edges, which boost the fact's score during retrieval. Retraction propagates through the CRDT ORSet. Confidence decays over time through configurable TTL decay. Agent trust scores range from 0 to 2, tracked by LWW registers, and contribute 20% of the hybrid reranking score. The quality gate prevents low-quality facts from entering the hive. Query expansion optionally adds synonyms to improve recall.

---

## Slide 19: Hive Mind -- Orchestration and Coordination

### Hive Mind -- Orchestration and Coordination

**CLI: `amplihack-hive`**

- `create` -- generate hive config with N agents
- `add-agent` -- add specialized agent with custom prompt
- `start` -- launch all agents (local subprocess or Azure)
- `status` -- check agent health and fact counts
- `stop` -- graceful shutdown

**Example Azure deployment**

| Resource                   | Name / Purpose                                                           |
| -------------------------- | ------------------------------------------------------------------------ |
| Azure Container Registry | Agent container images |
| Azure Service Bus | Topic `hive-graph`, one subscription per agent |
| Container Apps Environment | Managed container runtime                                                |
| Container Apps             | `amplihive-app-0`…`amplihive-app-19` (20 apps × 5 agents = 100 agents)   |
| Volume type                | Ephemeral (`EmptyDir`) — POSIX lock compatible, Kuzu works in containers |
| Memory backend             | `cognitive` (Kuzu) — identical to local development                      |

**Transports:**

| Transport           | Latency      | Scale                        |
| ------------------- | ------------ | ---------------------------- |
| `local`             | Microseconds | 1 machine                    |
| `redis`             | <1ms         | 10s of agents                |
| `azure_service_bus` | 10-100ms     | 100s of agents, multi-region |

**Coordination mechanisms:**

- DHT consistent hashing for fact placement
- Bloom filter gossip for convergence
- CRDT merge for consistency (ORSet + LWW)
- Federation tree for hierarchical organization
- RRF merge for multi-source result fusion

---

**Speaker Notes:**
Orchestration is managed through the amplihack-hive CLI. You create a hive config specifying the number of agents, add specialized agents with custom prompts, and start them locally or deploy to Azure. For Azure, we provision Container Registry for images, Service Bus for event transport, Azure Files for persistent Kuzu databases, and Container Apps for managed compute. Each Container App hosts up to 5 agent containers. We support three transports: local (microsecond latency, single machine), Redis (sub-millisecond, tens of agents), and Azure Service Bus (10-100ms, hundreds of agents across regions). Coordination uses five mechanisms: DHT for fact placement, bloom filter gossip for convergence, CRDTs for consistency, federation trees for hierarchy, and RRF merge for combining results from multiple sources.
