### Pre-commit build folders can live on another disk and go when their run ends

#### Added

- `AMPLIHACK_BUILD_TARGET_ROOT` names the folder the pre-commit hook puts its
  build folders in, ahead of the work root and the cache folder. It must be
  an existing private folder of the user, as the work root must be. When it
  is not usable, the hook prints one line and uses the usual location
  ([#3871](https://github.com/rysweet/amplihack-rs/issues/3871)).

#### Fixed

- A recipe run now removes, when it ends, the pre-commit build folders it
  created, even when its worktree is kept. A folder the run reused, one
  another active run records, and one a live process uses all stay. A
  folder the run created outside the hook's own folders, or with another
  name, stays with one warning line. The run end and `amplihack cleanup` read
  `AMPLIHACK_BUILD_TARGET_ROOT` from their own environment, so set it for the
  `amplihack recipe run` process and for cleanup too.

#### Known limits

- A pre-commit build folder that is a symbolic link stays at run end, with
  one warning line. On a host where a cargo wrapper replaces each new build
  folder with a link to another disk, set `AMPLIHACK_BUILD_TARGET_ROOT` to a
  folder on that disk, and the run end removes the folders there.
- Each recipe run removes the folders it created, so each turn of a goal loop
  or nested `default-workflow` run that commits compiles into a new folder.
