# Dynamic Debugger Skill

Interactive debugging for Python, C/C++, and Rust through natural language commands via the Debug Adapter Protocol (DAP) and Model Context Protocol (MCP).

## Quick Start

### Installation

1. **Install dap-mcp server:**

   ```bash
   pip install dap-mcp
   # or
   uv pip install dap-mcp
   ```

2. **Install language debuggers:**

   ```bash
   # Python
   pip install debugpy

   # C/C++/Rust (lldb with DAP support)
   # macOS: brew install llvm
   # Ubuntu: sudo apt install lldb
   ```

3. **Enable the skill** (opt-in):

   Edit `SKILL.md` frontmatter and remove or set to `false`:

   ```yaml
   disableModelInvocation: false # Enable auto-activation
   ```

   Or invoke explicitly:

   ```
   User: "Use the dynamic-debugger skill to debug this Python function"
   ```

### Basic Usage

Once enabled, just ask Claude to debug in natural language:

```
"Debug this Python function"
"Set a breakpoint at line 42"
"Step through this code"
"What's the value of userId?"
```

The skill automatically:

1. Detects debugging intent
2. Identifies project language
3. Starts dap-mcp server
4. Provides debugging capabilities
5. Cleans up on exit

## Supported Languages

**Current (via dap-mcp):**

- ✅ Python (debugpy)
- ✅ C/C++ (lldb)
- ✅ Rust (lldb)

**Templates only (`configs/future/`), unsupported by dap-mcp:**

- 📋 JavaScript/TypeScript
- 📋 Go
- 📋 Java
- 📋 .NET

## Documentation

- **SKILL.md** - Main skill file with quick start and navigation guide
- **reference.md** - Complete API reference for debugging commands
- **examples.md** - Working code examples for each supported language
- **patterns.md** - Production debugging patterns and best practices
- **tests/MCP_TESTING.md** - Testing protocol and validation guide

## Architecture

```
dynamic-debugger/
├── SKILL.md              # Main skill (progressive disclosure)
├── README.md             # This file
├── reference.md          # API reference (on-demand)
├── examples.md           # Working examples (on-demand)
├── patterns.md           # Best practices (on-demand)
├── configs/
│   ├── debugpy.json      # Python debugger config
│   ├── lldb.json         # C/C++/Rust debugger config
│   └── future/           # Unsupported debugger templates
├── scripts/
│   ├── start_dap_mcp.sh         # Server lifecycle
│   └── cleanup_debug.sh         # Cleanup
└── tests/                # Shell smoke tests and validation notes
```

## Features

- **Natural Language Interface**: Debug using conversational commands
- **Auto-Detection**: Automatically identifies debugging intent and language
- **Progressive Disclosure**: Loads docs on-demand (token efficient)
- **Resource Management**: 4GB memory limit, 30min session timeout
- **Graceful Cleanup**: Automatic cleanup on exit

## Testing

From the repository root, check both shell helpers for syntax errors and
verify that the debugpy and LLDB configurations exist.

```bash
bash amplifier-bundle/skills/dynamic-debugger/tests/test_e2e.sh
```

Follow [MCP testing](tests/MCP_TESTING.md) to check the server lifecycle
and debugging commands in a live session.

## Security Considerations

⚠️ **Important:**

- Full filesystem access required for debugging
- Debugger processes run with your user privileges
- Can access memory, environment variables, credentials
- **Only debug code you trust**

See SKILL.md Security section for complete details.

## Philosophy

- Ruthless simplicity: Delegates complexity to dap-mcp
- Zero-BS: All code works, no stubs
- Brick philosophy: Self-contained, regeneratable modules
- Progressive disclosure: load supporting files on demand

## Contributing

See [how to add debugger support](configs/future/README.md#how-to-add-support).

## License

Part of amplihack framework.

---

**Version**: 1.0.0
**Status**: Production-ready for Python, C/C++, Rust
**Maintained**: Yes
