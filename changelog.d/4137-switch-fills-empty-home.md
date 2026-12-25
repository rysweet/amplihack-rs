### `profile switch` puts a login into a home folder that never had one (#4137)

#### Added

- `amplihack profile switch <name>` moves the named login into `~/.claude` on a
  host whose home folder never had a login. Before, it stopped with
  `no login in ~/.claude; no swap`. The next switch returns the login to its
  own profile. A login that appears in `~/.claude` while the command runs stays
  there, nothing is moved, and the command says so. The rotator still does not
  fill an empty `~/.claude` by itself
  ([#4137](https://github.com/rysweet/amplihack-rs/issues/4137)).

#### Fixed

- A `switch` that was interrupted just after it made the link in the profile
  folder now finishes when the same command is run again. Before, it refused the
  profile as having no login of its own
  ([#4137](https://github.com/rysweet/amplihack-rs/issues/4137)).
