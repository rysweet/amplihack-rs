# Memory CLI Reference

This page documents the current top-level `amplihack memory` surface.

## Synopsis

```bash
amplihack memory <subcommand> [options]
```

## Supported Subcommands

| Subcommand | Purpose                                                        |
| ---------- | -------------------------------------------------------------- |
| `tree`     | Visualize the top-level session memory graph                   |
| `clean`    | Delete matching top-level session-memory rows                  |
| `export`   | Export an agent-local hierarchical memory store                |
| `import`   | Import an agent-local hierarchical memory store                |
| `status`   | Report the memory graph store's size and record count          |
| `compact`  | Write the memory graph store into a smaller file, after a copy |

## `memory tree`

`amplihack memory tree` renders the repo's top-level session memory graph using `MemoryDatabase`, the SQLite-backed store at `~/.amplihack/memory.db` by default.

```bash
amplihack memory tree [--session SESSION] [--type TYPE] [--depth N] [--backend sqlite]
```

### Options

| Flag                | Meaning                                              |
| ------------------- | ---------------------------------------------------- |
| `--session SESSION` | Filter by session ID                                 |
| `--type TYPE`       | Filter by the current legacy parser types            |
| `--depth N`         | Limit tree depth                                     |
| `--backend sqlite`  | Explicit SQLite backend selection for parity tooling |

### Current `--type` choices

The current parser accepts these legacy compatibility names:

- `conversation`
- `decision`
- `pattern`
- `context`
- `learning`
- `artifact`

### Examples

```bash
amplihack memory tree
amplihack memory tree --depth 2
amplihack memory tree --session demo_run_01
amplihack memory tree --type learning
amplihack memory tree --backend sqlite
```

## `memory clean`

`amplihack memory clean` removes top-level session-memory records from the SQLite store when their session ID matches a wildcard pattern.

```bash
amplihack memory clean --pattern PATTERN [--backend sqlite] [--no-dry-run] [--confirm]
```

### Options

| Flag               | Meaning                                                  |
| ------------------ | -------------------------------------------------------- |
| `--pattern`        | Wildcard pattern for matching session IDs                |
| `--backend sqlite` | Explicit SQLite backend selection for parity tooling     |
| `--no-dry-run`     | Delete matching sessions instead of reporting only       |
| `--confirm`        | Skip the interactive confirmation prompt before deletion |

### Examples

```bash
amplihack memory clean --pattern 'test_*'
amplihack memory clean --pattern 'old_run_*' --no-dry-run
amplihack memory clean --pattern 'tmp_*' --no-dry-run --confirm
```

## `memory export`

`memory export` copies an agent-local hierarchical memory store into a portable JSON file or raw Kuzu directory.

```bash
amplihack memory export --agent AGENT --output OUTPUT [--format {json,kuzu}] [--storage-path STORAGE_PATH]
```

### Options

| Flag                          | Meaning                                                |
| ----------------------------- | ------------------------------------------------------ |
| `--agent AGENT`               | Agent name to export                                   |
| `--output OUTPUT`             | Output file path for JSON or output directory for Kuzu |
| `--format {json,kuzu}`        | Export format; default is `json`                       |
| `--storage-path STORAGE_PATH` | Override the agent's hierarchical-memory storage path  |

### Examples

```bash
amplihack memory export --agent incident-memory-agent --output ./incident-memory.json
amplihack memory export --agent incident-memory-agent --output ./incident-memory-kuzu --format kuzu
```

## `memory import`

`memory import` loads a JSON export into an existing agent memory store, or replaces an agent's raw Kuzu store.

```bash
amplihack memory import --agent AGENT --input INPUT [--format {json,kuzu}] [--merge] [--storage-path STORAGE_PATH]
```

### Options

| Flag                          | Meaning                                               |
| ----------------------------- | ----------------------------------------------------- |
| `--agent AGENT`               | Target agent name                                     |
| `--input INPUT`               | Input file path for JSON or input directory for Kuzu  |
| `--format {json,kuzu}`        | Import format; default is `json`                      |
| `--merge`                     | Merge into existing memory instead of replacing it    |
| `--storage-path STORAGE_PATH` | Override the agent's hierarchical-memory storage path |

### Important caveat

`--merge` is supported only for JSON imports. Raw Kuzu imports replace the target store.

### Examples

```bash
amplihack memory import --agent incident-memory-agent --input ./incident-memory.json --merge
amplihack memory import --agent incident-memory-agent --input ./incident-memory-kuzu --format kuzu
```

## `memory status`

`amplihack memory status` reports the size and the record count of the
memory graph store. The store is `~/.amplihack/memory_graph.db`, or the path
in `AMPLIHACK_GRAPH_DB_PATH`.

```bash
amplihack memory status
```

It prints one `name: value` line per item:

| Line                | Value                                                                                     |
| ------------------- | ----------------------------------------------------------------------------------------- |
| `path`              | The store's path                                                                          |
| `main file bytes`   | The size of the main file                                                                 |
| `<file> bytes`      | The size of each sidecar file that exists: `.wal`, `.wal.checkpoint`, `.shadow` or `.tmp` |
| `link`              | The symbolic link the store path is, when it is one                                       |
| `link <file> bytes` | The size of each sidecar file beside the link that exists                                 |
| `total bytes`       | The main file and the sidecar files, beside it and beside the link, together              |
| `records`           | The nodes in all node tables                                                              |
| `relationships`     | The relationships in all relationship tables                                              |

When no store exists at the path, it prints `store: absent`, creates no file
or folder and exits 0. It opens an existing store read-only and writes
nothing to it. A read-only open takes no lock: a session that is writing to
the store neither stops the command nor is stopped by it. If a session writes
to the store while the command reads it, the command may print an error and
exit non-zero, or print counts from part-way through that write. Run it
again once the session has stopped.

When the store path is a symbolic link to a regular file, the command reads
that file and prints its path, not the link's. A broken link, or a link to
anything other than a regular file, stops the command with an error that
names the path. Nothing is changed.

The engine names sidecar files after the path a session opened, which may be
the link. A session that opens the store through the link keeps its
write-ahead log beside the link, not beside the file it points to. The
command then also prints a `link` line and a `link <file> bytes` line for
each sidecar file beside the link, and counts them in `total bytes`.

```text
path: /home/user/.amplihack/memory_graph.db
main file bytes: 9568256
total bytes: 9568256
records: 305
relationships: 200
```

## `memory compact`

`amplihack memory compact` writes the memory graph store into a new file that
holds the same records, after it keeps a copy of the store. The store's file
never shrinks. At each session stop, before it writes, the store merges the
space that earlier stops freed, and the stop writes into that space, so the
file grows by about what the stop adds rather than by what the store already
holds. A store that grew before this behaviour keeps its size: run
`memory compact` once to give back the space it lost then.

The command needs free space for a full backup copy of the store and a fresh
copy beside it (see [Disk space](#disk-space)). Run it when no session is
writing to the store. The command runs only when the operator starts it. No
hook or schedule runs it. It runs on Linux and macOS.

```bash
amplihack memory compact
```

It works in these steps:

1. It opens the store for writing. This fails while a session has the store
   open for writing. It writes the write-ahead log into the main file and
   closes the store.
2. It takes a write lock on the main file, the lock a session takes when it
   opens the store for writing, and holds it until step 7. It stops if a
   session opened the store for writing after step 1 and still has it open,
   or if a sidecar file holds bytes.
3. It copies the main file to `memory_graph.db.backup-<UTC time>` beside the
   store, for example `memory_graph.db.backup-20260101T120000Z`, and checks
   the copy's size. The copy is always a new file: if anything exists at that
   path, the command stops before it opens the store.
4. It opens the backup read-only and counts its nodes and relationships. It
   exports the backup to `memory_graph.db.compact-export/` and imports the
   export into a fresh `memory_graph.db.compact-new`. It stops unless the
   fresh file holds the same numbers of nodes and relationships.
5. It stops if the store's size or modification time has changed, and
   removes the store's empty sidecar files.
6. It renames the fresh file over the store.
7. It removes the export folder and releases the lock. The backup stays.

On a failure before step 6, it removes the export and the fresh file, leaves
the store with its records and exits non-zero. It never removes the backup;
remove it once the compacted store works. A file left by a stopped run, such
as `memory_graph.db.compact-new`, stops the next run until it is removed.

When the store path is a symbolic link to a regular file, the command
compacts that file and prints its path. The backup, the export, the fresh
file and the rename all go beside the file the link points to, and the link
is left as it is. A broken link, or a link to anything other than a regular
file, stops the command with an error that names the path. Nothing is
changed.

A session that opens the store through the link keeps its sidecar files
beside the link, because the engine names them after the path a session
opened. Compacting the file the link points to would not fold those files
in. If a sidecar file beside the link holds bytes, the command stops before
it opens the store, and again in step 2, naming each file and its size.
Open and close a session through the link so it folds the log into the
store, then run the command again. Removing the files instead discards the
writes they hold that are not yet in the store.

Compaction keeps every record. A store with little space to give back can
come out a few kilobytes larger. It prints one `name: value` line per item:

```text
path: /home/user/.amplihack/memory_graph.db
bytes before: 124194816
bytes after: 10141696
records: 3001
relationships: 1500
backup: /home/user/.amplihack/memory_graph.db.backup-20260101T120000Z
```

### Sessions during compaction

A read-only open of the store takes no lock, so it would not keep a session
from writing. Compaction therefore holds the lock a writing session takes,
from step 2 to step 7. It reads the store only through that lock's file
descriptor, to copy it, and exports the backup: closing any other descriptor
it held on the main file would release the lock.

A session that stops while compaction holds the lock cannot open the store
for writing. Its session-stop hook prints a warning and stores no learning
for that stop. A command that opens the store read-only, such as
`memory status`, still opens it, and reads either the store as it was before
step 6 or the compacted store.

The store engine opens the main file and then locks it, in two separate
calls. A session that opened the file before step 6, and that reaches its
lock only after compaction has released it, would write its learning into
the replaced file, where it is lost. Compaction holds the lock until the
export is removed to keep that window short.

### Disk space

A run writes three things beside the store: the backup, which is as large as
the main file; the export, which holds only the records; and the fresh file,
which is about as large as the main file when the store has little space to
give back, and smaller otherwise. Before a run, leave free on the store's
file system at least twice the main file's size, which `memory status`
prints, and a margin for the export. In tests on stores of about 10 MB, the
export was under a tenth of the main file's size.

Every run that reaches step 3 leaves its own backup under its own time,
whether it succeeds or fails. After a failure the store is unchanged, so
that run's backup can be deleted. A run that fails for lack of space removes
its export and fresh file, but not its backup.

## What the session-stop hook stores

At each session stop, the session-stop hook stores one learning per agent it
finds in the transcript. It opens the store once for all of them. Each
learning keeps at most 500 characters of the conversation and at most 500
characters of the session's first prompt. A learning whose agent and text the
store already holds is not stored again: the session is linked to the record
that exists. `memory clean` removes such a record only when no other session
links to it.

Before its first write, a stop lets the store merge the space that earlier
stops freed, and the stop's checkpoint writes into it. The file therefore
grows at each stop by about what the stop adds, however many records the store
holds. A stop that stores nothing writes nothing.

## Buffer pool

The store engine keeps the pages it reads and writes in a buffer pool. A
session stop and `memory status` open the memory graph store with a pool of
1 GiB. Without a setting, the engine sizes its pool at 80% of the machine's
memory, and the work it does at each open, each checkpoint and each
rolled-back write grows with that size. In a debug build on a machine with
247 GB of memory, a stop took about 0.66 s with the engine's pool and takes
about 0.18 s with 1 GiB.

A stop and `memory status` read only short values and counts. The engine
evicts pages to make room and reads them again when it needs them, so a store
larger than the pool still takes a stop and reports its status. The read of
memories at session start, `memory tree`, `memory clean` and
`memory compact` keep the engine's default pool. They read whole memory
records, which in stores written before the task was cut can hold long
texts, or they export and import the whole store. With a smaller pool, these
reads can fail on a large store.

To set another size for a stop and `memory status`, give it in bytes in
`AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES`. A value of 0 keeps the engine's
default pool.

```bash
AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES=0 amplihack memory status
```

A value that is not a number of bytes, or a pool too small for the engine,
makes `memory status` fail with an error. The session-stop hook then prints
a warning and stores no learning for that stop.

## What Is Still Not Exposed by the Top-Level CLI

The current top-level parser does **not** expose these older surfaces:

- `amplihack memory evaluate`

If you need the backend evaluation module directly, run:

```bash
amplihack memory cli_evaluate --backend sqlite
```
