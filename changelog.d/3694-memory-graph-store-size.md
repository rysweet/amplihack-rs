### The memory graph store holds each session learning once and reports its size

#### Added

- `amplihack memory status` prints the memory graph store's path, the size of
  its main file and of each sidecar file in bytes, the total, and its node
  and relationship counts. It opens the store read-only. When no store exists,
  it says so, creates nothing and exits 0.
- `amplihack memory compact` writes the store into a new file that holds the
  same records. It first copies the store to
  `memory_graph.db.backup-<UTC time>` beside it, and it swaps the new file in
  only when the node and relationship counts match and the store did not
  change meanwhile. It runs only when the operator starts it.

#### Fixed

- The session-stop hook kept the whole first prompt of a session in each
  learning's `task` field. The store writes a whole column again at each
  checkpoint without reusing the old space, so long prompts made the file grow
  faster with every stop. The task now keeps 500 characters, as the content
  does.
- A stop stores all its learnings in one open of the store, so it makes one
  checkpoint, not one per agent.
- A learning whose agent and text the store already holds, from another
  session, is no longer stored as a new record. The new session is linked to
  the existing record, and `memory clean` keeps a record that another session
  still links to.
  ([#3694](https://github.com/rysweet/amplihack-rs/issues/3694))
