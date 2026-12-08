### The memory graph store grows at each session stop by what the stop adds

#### Fixed

- At each session stop, the memory graph store grew by about 100 to 260
  bytes for every record it already held. The store engine writes the columns
  a checkpoint rewrites into new space, and the list of space it frees was
  saved before its neighbouring parts were merged, so the next stop found no
  part large enough to reuse. Before its first write, a stop now lets the
  engine merge that space, and the stop's checkpoint writes into it. In a
  measurement on a store with 1,000 records, growth per stop fell from 162 KB
  to 3.5 KB. A stop that stores nothing still writes nothing.
- A store that grew before this change keeps its size. Run
  `amplihack memory compact` once to give back the space it lost. The command
  needs free space for a full backup copy of the store and a fresh copy beside
  it, and runs with no session writing to the store.

#### Changed

- A session stop and `amplihack memory status` open the memory graph store
  with a buffer pool of 1 GiB. The engine's default pool is 80% of the
  machine's memory, and its cost grows with that memory: in a debug build on
  a machine with 247 GB, a session stop took about 0.66 s, and now takes about
  0.18 s. A store larger than the pool still works for both. The read of memories at
  session start, `memory tree`, `memory clean` and `memory compact` keep the
  engine's default pool, because they can need more memory on a large store.
  `AMPLIHACK_GRAPH_DB_BUFFER_POOL_BYTES` sets the size in bytes, and 0 keeps
  the engine's default.
  ([#3720](https://github.com/rysweet/amplihack-rs/issues/3720))
