# Memory-Enabled Agents API Reference

## Documentation

- [Agent Memory Quickstart](../howto/agent-memory-quickstart.md)
- [Memory-enabled agents architecture](../concepts/memory-enabled-agents-architecture.md)
- [Memory tutorial](../tutorials/memory-enabled-agents-getting-started.md)
- [How to integrate memory into agents](../howto/integrate-memory-into-agents.md)
- [Memory CLI reference](./memory-cli-reference.md)

## Memory interfaces

The repository has two memory interfaces.

- the in-repo CLI memory backend under `crates/amplihack-memory/`
- the generated `amplihack new --enable-memory` scaffold that packages `amplihack_memory` helpers into a standalone agent bundle

For the standalone SQLite library, see the `amplihack-memory-lib` package docs.
