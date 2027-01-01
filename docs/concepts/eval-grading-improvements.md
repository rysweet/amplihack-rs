# Eval Grading Improvements

## Correct-first grading

For each deterministic dimension, `deterministic_grade` in
`crates/amplihack-agent-eval/src/long_horizon.rs` checks the answer
against the rubric using case-insensitive substring matches.

1. Start with the fraction of required keywords present, or 0.5 if the
   rubric has no required keywords.
2. Add 0.25 for each matching acceptable paraphrase, up to a score of 1.
3. A matching incorrect pattern sets the score to zero unless the answer
   contains every keyword in a nonempty required set or at least one
   acceptable paraphrase.

Suppose the question asks for the current budget, the only required
keyword is `$1.4M` and `$1.2M` is an incorrect pattern. “The budget
increased from $1.2M to $1.4M” earns full credit because it gives the
current value. Mentioning the old value explains the change. An answer
giving only the old value scores zero.

## Entity-Linked Retrieval

Standard context-based search misses questions targeting structured entity IDs
(e.g., `INC-2024-089`, `CVE-2024-12345`). Entity-linked retrieval extracts these
IDs and searches across ALL contexts.

### How It Works

1. Extract entity IDs from question using regex patterns
2. For each entity ID, search ALL memory contexts (not just the current one)
3. Aggregate and deduplicate retrieved facts
4. Return enriched fact list

### Supported Entity ID Patterns

| Pattern          | Example        | Use Case                    |
| ---------------- | -------------- | --------------------------- |
| `INC-YYYY-NNN`  | INC-2024-089   | Security incidents, outages |
| `CVE-YYYY-NNNNN`| CVE-2024-12345 | Vulnerability tracking      |
| `PROJ-NNN`      | PROJ-456       | Project management          |
| `SRV-NNN`       | SRV-789        | Infrastructure inventory    |

## Multi-Entity Retrieval

For questions requiring multi-hop reasoning across multiple entities:

1. Identify all named entities in the question
2. Retrieve facts for each entity independently
3. Combine with context overlap detection
4. Support cross-entity relationship traversal

This handles questions like "Compare the response times of INC-2024-089 and
INC-2024-102" where facts about both incidents must be retrieved.

## Best Practices

1. **Deterministic before semantic** — Check for exact/pattern matches first;
   fall back to LLM grading only for ambiguous cases
2. **Correct-first logic** — Always check for correct answers before penalizing
   for incorrect patterns
3. **Cross-context retrieval** — For structured IDs, search all contexts,
   not just the current one
4. **Multi-vote grading** — Use 3+ grading votes and take the median

## Related

- [Eval System Architecture](../concepts/eval-system-architecture.md) — full evaluation system overview
- [Eval Retrieval Reference](../reference/eval-retrieval-reference.md) — retrieval method specifications
