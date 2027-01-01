### `sessions archive` takes a new project when the archive folder is a link

Fixes [#4231](https://github.com/rysweet/amplihack-rs/issues/4231).

#### Fixed

- With an archive folder that is a symbolic link, the first session of a
  project that had no folder in the archive yet was reported as
  `write failed (I/O error)` and archived only by the next run. It is now
  archived by the first.
