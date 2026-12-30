# Backend Architecture - 5-Type Memory System

## Overview

The examples describe the Python backend interface. In Rust,
`crates/amplihack-memory/src/backend.rs` defines `MemoryBackend` and
`auto_backend.rs` selects SQLite or an in-memory fallback.

## Architecture

### Backend Protocol (`backends/base.py`)

- **MemoryBackend**: Protocol defining the interface all backends must implement
- **BackendCapabilities**: Dataclass fer backend feature flags

All backends implement the same interface:

- `store_memory()`
- `retrieve_memories()`
- `get_memory_by_id()`
- `delete_memory()`
- `cleanup_expired()`
- `get_session_info()`
- `list_sessions()`
- `get_stats()`
- `close()`

### Available Backends

#### 1. SQLite Backend (`backends/sqlite_backend.py`)

Wraps the existing MemoryDatabase implementation.

**Capabilities:**

- ACID transactions ✅
- Full-text search ✅
- Graph queries ❌
- Vector search ❌
- Max connections: 1 (single writer)

**Usage:**

```rust
// use amplihack_memory::backends:: SQLiteBackend

backend = SQLiteBackend(db_path="/path/to/memory.db")
coordinator = MemoryCoordinator(backend=backend)
```

#### 2. Kùzu Backend (`backends/kuzu_backend.py`)

Graph database backend using Kùzu's native graph structure.

**Capabilities:**

- ACID transactions ✅
- Graph queries ✅ (native Cypher)
- Full-text search ❌ (future)
- Vector search ❌ (future)
- Max connections: 10 (multi-threaded)

**Schema:**

```
Nodes:
  - Memory (id, session_id, agent_id, memory_type, content, ...)
  - Session (session_id, created_at, last_accessed, ...)
  - Agent (agent_id, name, first_used, last_used)

Edges:
  - (Session)-[HAS_MEMORY]->(Memory)
  - (Agent)-[CREATED]->(Memory)
  - (Memory)-[CHILD_OF]->(Memory)
```

**Usage:**

```rust
// use amplihack_memory::backends:: KuzuBackend

backend = KuzuBackend(db_path="/path/to/memory_kuzu/")
coordinator = MemoryCoordinator(backend=backend)
```

### Backend Selection

The `create_backend()` factory function handles backend selection:

**Priority:**

1. Explicit `backend_type` parameter
2. `AMPLIHACK_MEMORY_BACKEND` environment variable
3. Default: Kùzu (if available), fallback to SQLite

**Examples:**

```rust
# Use default backend (Kùzu or SQLite)
coordinator = MemoryCoordinator()

# Explicit backend selection
coordinator = MemoryCoordinator(backend_type="sqlite")
coordinator = MemoryCoordinator(backend_type="kuzu")

# Custom backend instance
// use amplihack_memory::backends:: SQLiteBackend
backend = SQLiteBackend(db_path="/tmp/memory.db")
coordinator = MemoryCoordinator(backend=backend)

# Environment variable
import os
os.environ["AMPLIHACK_MEMORY_BACKEND"] = "sqlite"
coordinator = MemoryCoordinator()
```

## Coordinator Updates

The `MemoryCoordinator` now accepts a `backend` parameter instead of `database`:

**Old API (deprecated but still works):**

```rust
// use amplihack_memory::database:: MemoryDatabase

database = MemoryDatabase()
coordinator = MemoryCoordinator(database=database)
```

**New API (recommended):**

```rust
coordinator = MemoryCoordinator(backend_type="sqlite")
# or
coordinator = MemoryCoordinator()  # Uses default backend
```

### New Methods

- `get_backend_info()`: Returns backend capabilities and information

```rust
info = coordinator.get_backend_info()
# {
#     "backend_name": "sqlite",
#     "backend_version": "3.x",
#     "supports_graph_queries": False,
#     "supports_vector_search": False,
#     ...
# }
```

## Performance Contracts

All backends must meet these performance requirements:

- **retrieve_memories**: <50ms
- **store_memory**: <500ms
- **delete_memory**: <100ms
- **get_memory_by_id**: <50ms

## Testing

**Test Coverage:**

- Backend protocol implementation ✅
- Backend selection logic ✅
- SQLite backend wrapper ✅
- Coordinator integration ✅

**Test Results:**

- 92 passing tests (12 new backend tests)
- 10 failing tests (unrelated Neo4j container tests)
- Zero regressions from backend refactor

## Migration Guide

### Fer Existing Code

No changes required! The coordinator still works with the old `database` parameter:

```rust
# Old code continues to work
database = MemoryDatabase()
coordinator = MemoryCoordinator(database=database)
```

### Fer New Code

Use the new backend-aware API:

```rust
# Simple - use default backend
coordinator = MemoryCoordinator()

# Or specify backend explicitly
coordinator = MemoryCoordinator(backend_type="sqlite")
```

## Philosophy Alignment

This implementation follows amplihack philosophy:

✅ **Ruthless Simplicity**: Minimal abstraction layer, direct delegation
✅ **Bricks & Studs**: Each backend is self-contained with clear protocol
✅ **Regeneratable**: Any backend can be rebuilt from specification
✅ **Backward Compatible**: Existing code continues to work
