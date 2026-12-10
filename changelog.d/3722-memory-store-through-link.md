### Memory status and compact work on a store reached through a symbolic link

#### Fixed

- `amplihack memory status` and `amplihack memory compact` refused a memory
  graph store whose path is a symbolic link. They now resolve the link and
  work on the regular file it points to, and print that file's path. Compact
  writes the backup, the export and the fresh file beside that file and
  leaves the link as it is. A broken link, or a link to anything other than
  a regular file, stops either command with an error naming the path, and
  nothing changes.
- The engine names its sidecar files after the path a session opened, so a
  session that opens the store through the link keeps its write-ahead log
  beside the link. `memory status` prints those files on `link <file> bytes`
  lines and counts them in `total bytes`. `memory compact` stops, naming each
  file and its size, if one of them holds bytes, so it never rebuilds the
  store without writes that only that log holds.
  ([#3722](https://github.com/rysweet/amplihack-rs/issues/3722))
