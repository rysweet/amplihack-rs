# MCP Manager

This example shows how to design a configuration manager for MCP (Model Context Protocol) servers. The directory contains a [guide to building your own tool](HOW_TO_CREATE_YOUR_OWN.md) and a [sample configuration](tests/fixtures/sample_config.json). It ships no executable or Python library.

The operations and outputs below describe the interface to implement.

## Features

- **List all MCP servers** with status
- **Enable/disable servers** with atomic writes
- **Validate configuration** for errors
- **Automatic backups** before modifications
- **Rollback on errors** to prevent data loss
- **Immutable operations** for safety

## Schema Compatibility

The example stores server objects in `enabledMcpjsonServers`. Check the schema of your installation before adapting it. A setting that expects a list of server names cannot accept these objects.

## Example operations

### List All MCP Servers

```text
list
```

Output:

```
+----------------+-----------+----------------------+---------+----------+
| Name           | Command   | Args                 | Enabled | Env Vars |
+----------------+-----------+----------------------+---------+----------+
| test-server-1  | node      | server.js            | Yes     | API_KEY  |
| test-server-2  | python    | -m test_module       | No      | (none)   |
+----------------+-----------+----------------------+---------+----------+
```

### Enable an MCP Server

```text
enable <server-name>
```

Example:

```text
enable test-server-2
```

Output:

```
Created backup: settings_backup_20231123_153045.json
Successfully enabled server: test-server-2
```

### Disable an MCP Server

```text
disable <server-name>
```

Example:

```text
disable test-server-1
```

Output:

```
Created backup: settings_backup_20231123_153120.json
Successfully disabled server: test-server-1
```

### Validate Configuration

```text
validate
```

Output (valid):

```
✓ Configuration is valid
```

Output (invalid):

```
Configuration validation errors:
  - Server 'bad-server' (index 2): name is required
  - Duplicate server name: test-server
```

## Architecture

Divide the implementation into four modules.

### Module 1: config_manager.py

**Purpose**: Safe atomic operations on .claude/settings.json

- `read_config()` - Read and parse settings.json
- `write_config()` - Atomic write with temp file pattern
- `backup_config()` - Create timestamped backup
- `restore_config()` - Restore from backup

### Module 2: mcp_operations.py

**Purpose**: Business logic for MCP server management

- `MCPServer` - Data model with validation
- `list_servers()` - Get all servers from config
- `enable_server()` - Enable server (immutable)
- `disable_server()` - Disable server (immutable)
- `validate_config()` - Validate entire configuration

### Module 3: Command handlers

**Purpose**: Command-line interface

- `cmd_list()` - List command handler
- `cmd_enable()` - Enable command handler
- `cmd_disable()` - Disable command handler
- `cmd_validate()` - Validate command handler
- `main()` - CLI entry point

### Module 4: `__init__.py`

**Purpose**: Public API surface

Exports all public functions and classes for programmatic use.

## Configuration Schema

The example uses this structure for the settings file:

```json
{
  "enabledMcpjsonServers": [
    {
      "name": "server-name",
      "command": "path/to/command",
      "args": ["--arg1", "value1"],
      "env": { "KEY": "value" },
      "enabled": true
    }
  ]
}
```

**IMPORTANT**: Only the `enabledMcpjsonServers` array is modified. All other settings are preserved.

## Safety Features

### Atomic Writes

All modifications use atomic write pattern:

1. Write to temporary `.tmp` file
2. Rename to target (atomic on POSIX)
3. No partial writes if interrupted

### Automatic Backups

Before any modification:

1. Create timestamped backup
2. Keep last 10 backups
3. Auto-cleanup older backups

### Rollback on Error

If any operation fails:

1. Restore from backup automatically
2. Configuration remains unchanged
3. Error message explains what went wrong

### Immutable Operations

Business logic operations:

- Never modify input config
- Always return new config dict
- Keep reads and writes separate from server selection

## Programmatic Usage

After implementing the modules, try this example on a temporary copy of `sample_config.json` in your working directory.

```python
from pathlib import Path
from mcp_manager import (
    read_config,
    list_servers,
    enable_server,
    write_config,
    backup_config,
)

# Read config
config_path = Path("sample_config.json")
config = read_config(config_path)

# List servers
servers = list_servers(config)
for server in servers:
    print(f"{server.name}: {'enabled' if server.enabled else 'disabled'}")

# Enable a server
backup_path = backup_config(config_path)
new_config = enable_server(config, "test-server-2")
write_config(config_path, new_config)
```

## Testing

Use a temporary copy of [the fixture](tests/fixtures/sample_config.json) to check the implementation.

- List both servers and confirm only `test-server-1` starts enabled.
- Enable `test-server-2` and verify that `hooks` and `permissions` are unchanged.
- Simulate a failed update and compare the restored configuration with the backup.

## Error Handling

### Server Not Found

```text
enable nonexistent
Error enabling server (rolled back): Server not found: nonexistent
```

### Invalid Configuration

```text
validate
Configuration validation errors:
  - Server '' (index 0): Server name is required
  - Server 'Bad Name' (index 1): Server name must be lowercase with no spaces
```

### File Not Found

```text
list
Error listing servers: Configuration file not found: .claude/settings.json
```

## Design principles

Give each module one responsibility and keep the operations independent of file I/O.

## Contributing

When extending MCP Manager:

1. Follow the brick architecture pattern
2. Maintain immutability in operations
3. Add tests for new functionality
4. Update this README
