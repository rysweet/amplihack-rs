### Skip every login named in an optional shared exclude file

#### Added

- `amplihack profile rotate`, `amplihack profile usage` and
  `amplihack profile verify` read an optional second exclude list from a
  file named by `AMPLIHACK_CLAUDE_EXCLUDE_FILE` or by a new `exclude_file=`
  key in `<root>/.auto-switch`. A variable that is not empty wins over the
  key, and a relative path is taken from the profile root. The file holds
  one profile name per line; blank lines and lines starting with `#` are
  skipped. Any other line that is not a valid name, such as `a,b` or
  `a  # note`, makes the file unreadable, as an invalid name does in the
  `exclude` list, and a file over 64 KiB is not read.
- Its names are excluded together with the `exclude` list by the one reader
  every caller uses, so the rotate cycle, its confirming re-read, the walk
  of the candidates, `profile usage`, `profile verify` and auto-switch
  candidate selection all apply the same list. A login named in it is never
  probed, read or chosen. The names are never written into
  `.auto-switch`.
- A shared file that is missing, too large, not UTF-8, has an invalid
  line, cannot be read, is not a regular file of yours or is writable by
  group or others leaves the local `exclude` list in force. It is never read as an empty list or as every
  profile, and rotation is not paused. Each rotate cycle writes one line to
  the rotate log, and `profile usage` and `profile verify` print one line
  on stderr.
- The file is read once for each rotate cycle, and every step of the cycle
  uses that read, so a file that changes or becomes unreadable while the
  cycle runs does not change its list. amplihack takes no lock on the file:
  a tool that writes it must replace it atomically, by writing a temporary
  file and renaming it over the old one.
- `amplihack profile auto-switch status` shows the list in force on its
  `exclude:` line and, when a shared file is named, a
  `shared exclude file:` line with its names or `unreadable`.
  `auto-switch exclude` changes the local list only.
- With neither the variable nor the key set, nothing changes. An older
  `amplihack` binary counts a settings file with the new key as corrupt and
  excludes every profile. `auto-switch on` and `off`, recovering a private
  settings file of yours that parses but is invalid, keep its
  `exclude_file=` key with its `exclude` list.
