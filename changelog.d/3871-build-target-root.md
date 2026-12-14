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
  another active run records, and one a live process uses all stay.
