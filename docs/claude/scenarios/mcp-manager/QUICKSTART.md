# MCP Manager Quickstart Guide

Use this walkthrough to check an implementation of the [MCP Manager example](README.md).
This directory contains documentation and a [sample configuration](tests/fixtures/sample_config.json).
The inputs below illustrate operations and expected results. They are not shell commands.

## Example session

### 1. Start with an empty server list

```text
list
```

**Output:**

```
No MCP servers configured
```

### 2. Add Your First MCP Server

Let's add the filesystem MCP server:

```text
add filesystem npx -- -y @modelcontextprotocol/server-filesystem
```

**Output:**

```
Created backup: settings_backup_20251124_020634_786095.json
Successfully added server: filesystem (enabled)
```

### 3. List Servers Again

```text
list
```

**Output:**

```
+-----------------+---------+---------------------------------------------+---------+----------+
| Name            | Command | Args                                        | Enabled | Env Vars |
+-----------------+---------+---------------------------------------------+---------+----------+
| filesystem      | npx     | -y @modelcontextprotocol/server-filesyst... | Yes     | (none)   |
+-----------------+---------+---------------------------------------------+---------+----------+
```

### 4. Show Server Details

```text
show filesystem
```

**Output:**

```
Server: filesystem
=======================
Command:  npx
Args:     -y @modelcontextprotocol/server-filesystem
Enabled:  Yes

Environment Variables: (none)
```

### 5. Disable a Server

```text
disable filesystem
```

**Output:**

```
Created backup: settings_backup_20251124_020747_827593.json
Successfully disabled server: filesystem
```

### 6. Re-enable a Server

```text
enable filesystem
```

**Output:**

```
Created backup: settings_backup_20251124_020759_130192.json
Successfully enabled server: filesystem
```

### 7. Remove a Server

```text
remove filesystem --force
```

**Output:**

```
Created backup: settings_backup_20251124_020811_018707.json
Successfully removed server: filesystem
```

---

## Example conversation

A conversational interface could support the same operations.

```
You: "List all my MCPs"
Claude: [Shows formatted list of MCP servers]

You: "Add the filesystem MCP server"
Claude: [Guides you through interactive setup]

You: "Enable the filesystem server"
Claude: [Enables the server and confirms]

You: "Show me the filesystem MCP details"
Claude: [Displays server configuration]
```

---

## Common MCP Servers

### Filesystem MCP

```text
add filesystem npx -- -y @modelcontextprotocol/server-filesystem
```

### GitHub MCP

```text
add github npx -- -y @modelcontextprotocol/server-github
```

### Puppeteer MCP (Browser Automation)

```text
add puppeteer npx -- -y @modelcontextprotocol/server-puppeteer
```

### Azure MCP (with environment variables)

```text
add azure npx -- -y @modelcontextprotocol/server-azure \
  --env AZURE_SUBSCRIPTION_ID=your-sub-id \
  --env AZURE_TENANT_ID=your-tenant-id
```

---

## Key Commands Reference

| Command    | Purpose          | Example                                |
| ---------- | ---------------- | -------------------------------------- |
| `list`     | Show all servers | `list`                                 |
| `add`      | Add new server   | `add <name> <command> <args...>`       |
| `enable`   | Enable server    | `enable <name>`                        |
| `disable`  | Disable server   | `disable <name>`                       |
| `show`     | Show details     | `show <name>`                          |
| `remove`   | Remove server    | `remove <name>`                        |
| `validate` | Check config     | `validate`                             |
| `export`   | Export config    | `export backup.json`                   |
| `import`   | Import config    | `import backup.json`                   |

---

## Safety Features

Each modification should meet these requirements.

- **Creates automatic backup** (timestamped)
- **Uses atomic writes** (no partial updates)
- **Validates configuration** before writing
- **Rolls back on errors** (restores from backup)

Use a separate backup directory for the example so it cannot overwrite your settings.

---

## Next Steps

- **Full documentation**: See [README.md](./README.md)
- **Developer guide**: See [HOW_TO_CREATE_YOUR_OWN.md](./HOW_TO_CREATE_YOUR_OWN.md)
