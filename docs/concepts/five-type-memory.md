# Memory types and storage

`amplihack memory tree --type` accepts `conversation`, `decision`, `pattern`, `context`, `learning` and `artifact`. Use `artifact` for binary or large payloads.

## Related documentation

- [Agent Memory Quickstart](../howto/agent-memory-quickstart.md)
- [Memory Backend Architecture](./memory-backend-architecture.md)
- [Memory Backend Reference](../reference/memory-backend.md)
- [LadybugDB Reference](../reference/ladybug-reference.md)
- [Memory Tree](./memory-tree.md)

## Choosing a backend

- **The in-repo CLI memory backend** — exposed by the `amplihack memory`
  subcommands (`tree`, `export`, `import`, `clean`) and backed by either
  SQLite or LadybugDB. See
  [Memory Backend Architecture](./memory-backend-architecture.md).
- **The generated `amplihack new --enable-memory` scaffold** — a standalone
  goal-agent package that ships its own local `./memory/` directory and its
  own backend selection. See
  [Agent Memory Quickstart](../howto/agent-memory-quickstart.md).
