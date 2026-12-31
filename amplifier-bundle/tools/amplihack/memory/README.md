# Agent Memory System - Claude Tools Integration

A high-performance, thread-safe memory system for AI agents with session isolation and secure SQLite backend.

## Overview

The memory system provides:

- ✅ **Session-based isolation**: Each conversation session has isolated memory space
- ✅ **Agent namespacing**: Memories organized by agent identifiers
- ✅ **Secure storage**: 600-permission SQLite files with ACID compliance
- ✅ **Graceful degradation**: Optional activation for zero-impact integration

## Integration

`crates/amplihack-memory` exposes `MemoryManager` for memory operations,
`MemoryEntry` for individual records and `MemoryDatabase` when the `sqlite`
feature is enabled. See `INTEGRATION_GUIDE.md` for integration patterns.

## Quick Start

### Basic Usage

```rust
use amplihack_memory::{get_memory_manager, MemoryType};

// Get memory manager for current session
let memory = get_memory_manager(None)?;

// Store agent memory
let memory_id = memory.store(
    "architect",
    "API Design Decision",
    "Decided to use REST API with JSON responses",
    MemoryType::Decision,
    8,
    &["api", "architecture"],
)?;

// Retrieve memories
let decisions = memory.retrieve(
    Some("architect"),
    Some(MemoryType::Decision),
    Some(7),
    None,
)?;
```

### Context Preservation

```rust
use amplihack_memory::context_preservation::{
    preserve_current_context, restore_latest_context,
};

// Preserve conversation context
let memory_id = preserve_current_context(
    "orchestrator",
    "Working on user authentication system",
    &["Using JWT tokens", "REST API pattern"],
    &["Design user model", "Create auth endpoints"],
)?;

// Restore context later
if let Some(context) = restore_latest_context("orchestrator")? {
    println!("Summary: {}", context.conversation_summary);
}
```

## Key Features

### 1. Agent Memory Integration

```rust
use amplihack_memory::{get_memory_manager, MemoryType};

pub struct ArchitectAgent {
    memory: Option<MemoryManager>,
    agent_id: String,
}

impl ArchitectAgent {
    pub fn new(session_id: Option<&str>) -> Self {
        let memory = get_memory_manager(session_id).ok();
        Self { memory, agent_id: "architect".to_string() }
    }

    pub fn make_decision(&self, context: &str, decision: &str) -> Option<String> {
        let memory = self.memory.as_ref()?;
        memory.store(
            &self.agent_id,
            &format!("Decision: {context}"),
            decision,
            MemoryType::Decision,
            8,
            &[],
        ).ok()
    }
}
```

### 2. Workflow State Management

```rust
use amplihack_memory::context_preservation::ContextPreserver;

let preserver = ContextPreserver::new(None);
let workflow_id = preserver.preserve_workflow_state(
    "API_Development",
    "implement_auth",
    &["design_schema", "create_models"],
    &["write_tests", "deploy"],
    &[("design_schema".into(), json!({"tables": 5}))].into_iter().collect(),
    None,
)?;
```

### 3. Multi-Agent Collaboration

```rust
// Share insights between agents
memory.store(
    "architect",
    "Insight for Backend Team: Database Choice",
    "PostgreSQL selected for ACID compliance",
    MemoryType::Context,
    6,
    &["collaboration", "backend_team", "database"],
)?;
```

### 4. Performance Optimization

```rust
// Batch operations for efficiency
let batch_memories = vec![
    BatchEntry { agent_id: "agent1", title: "Memory 1", content: "Content 1" },
    BatchEntry { agent_id: "agent2", title: "Memory 2", content: "Content 2" },
];
let memory_ids = memory.store_batch(&batch_memories)?;

// Efficient filtering
let recent_decisions = memory.retrieve(
    Some("architect"),
    Some(MemoryType::Decision),
    Some(8),
    Some(10),
)?;
```

### 5. Graceful Degradation

```rust
use amplihack_memory::activate_memory;

// Disable memory for performance-critical operations
activate_memory(false);
// ... perform critical operations ...
activate_memory(true);

// Safe operations with fallback
if let Ok(memory) = get_memory_manager(None) {
    let _ = memory.store(...)?; // Store if available
}
// Continue without memory if unavailable
```

## Testing

Measure storage, filtered retrieval and text search separately. Exercise
concurrent reads and writes and verify that queries stay within the
requested session and agent namespace.

## Architecture

```
.claude/tools/amplihack/memory/
├── mod.rs                   # Integration interface
├── context_preservation.rs  # Context utilities
├── examples.rs             # Usage examples
├── INTEGRATION_GUIDE.md    # Comprehensive guide
└── README.md              # This overview

src/amplihack/memory/
├── mod.rs                # Public API
├── manager.rs            # MemoryManager interface
├── database.rs           # SQLite backend
├── models.rs             # Data models
├── maintenance.rs        # Cleanup utilities
└── README.md            # Core documentation
```

## Memory Types

- `CONVERSATION` - Chat history and context
- `DECISION` - Architecture and design decisions
- `PATTERN` - Recognized code patterns
- `CONTEXT` - Session context and state
- `LEARNING` - Accumulated knowledge
- `ARTIFACT` - Generated code, docs, etc.

## Database Schema

- **memory_entries**: Core memory storage with full indexing
- **sessions**: Session tracking and isolation
- **session_agents**: Agent activity tracking
- Optimized indexes for <50ms operations

## Security Features

- Database files with 600 permissions (owner read/write only)
- Parameterized queries prevent SQL injection
- Session-based isolation prevents cross-session access
- Optional memory expiration for sensitive data

## Maintenance

```rust
use amplihack_memory::maintenance::MemoryMaintenance;

let maintenance = MemoryMaintenance::new()?;
maintenance.cleanup_expired()?;          // Remove expired memories
maintenance.cleanup_old_sessions(30)?;   // Remove old sessions
maintenance.vacuum_database()?;          // Optimize database
maintenance.optimize_indexes()?;         // Update query optimization
```

## Error Handling

The system includes comprehensive error handling:

- Graceful degradation when memory unavailable
- Safe operations with fallback patterns
- Input validation and sanitization
- Detailed logging for debugging

## Examples

See `examples.rs` for complete working examples:

- Basic agent memory integration
- Context preservation patterns
- Multi-agent collaboration
- Performance optimization
- Error handling patterns

## Configuration

### Environment Variables

```bash
# Custom database location
export AMPLIHACK_MEMORY_DB="/custom/path/memory.db"

# Enable/disable memory system
export CLAUDE_MEMORY_ENABLED="true"

# Performance tuning
export AMPLIHACK_MEMORY_CACHE_SIZE="268435456"  # 256MB
export AMPLIHACK_MEMORY_TIMEOUT="30"           # 30 seconds
```

### Default Database Location

```
~/.amplihack/memory.db
```
