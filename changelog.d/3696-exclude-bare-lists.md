### A bare `profile auto-switch exclude` lists the exclusions and changes nothing

#### Changed

- `amplihack profile auto-switch exclude` with no arguments prints the local
  exclude list, and the shared exclude file's names when one is named. It
  takes no lock and writes nothing. It exits non-zero when
  `<root>/.auto-switch` is unreadable or unsafe.
- `rotate switch` to an excluded profile now says to run
  `amplihack profile auto-switch exclude --remove <name>`.

#### Added

- `--clear` empties the list. `--add <name,...>` appends names not yet in it.
  `--remove <name,...>` drops exactly the names given and keeps every other
  entry; a name not in the list prints a note. Names given without a flag
  still replace the whole list.
- Every change prints the list before and after, then `changed:` or
  `unchanged:` with the path of `<root>/.auto-switch`, and the shared exclude
  file's names marked as not changed. The shared file is never written.
- Names that are all empty, such as `exclude ""`, are refused with a pointer
  to `--clear`. Combining the forms is a usage error.
