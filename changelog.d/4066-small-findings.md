### Small findings in publishing, finalization and runtime folders (#4066)

#### Fixed

- A file moved unchanged into `run/reports/` is now reported by the staging helper, which
  stages the deletion and does not commit the new copy
  ([#2855](https://github.com/rysweet/amplihack-rs/issues/2855)).
- With `strict_delivery` set to a value that is not `false`, `step-04` treats
  the base branch as given, and a value that is not a boolean is refused there
  as `step-03` refuses it
  ([#2418](https://github.com/rysweet/amplihack-rs/issues/2418)).
- Repository names and pull request URLs now compare without case in
  finalization and in pull request scope
  ([#2903](https://github.com/rysweet/amplihack-rs/issues/2903)).
- An issue that the task text names only as a bare `#N` is referred to with
  `Refs`, so merging the pull request does not close it
  ([#1603](https://github.com/rysweet/amplihack-rs/issues/1603)).
- Without `AMPLIHACK_RUNTIME_ROOT` or `XDG_RUNTIME_DIR`, the launcher and the
  provenance log use `${TMPDIR:-/tmp}/amplihack-runtime-<uid>`, as the shell
  helper does, and no longer a folder that all users of a host share
  ([#2160](https://github.com/rysweet/amplihack-rs/issues/2160)).
- The commit-hook repair loop uses the shared usage-limit check, the takeover
  check logs each read it could not make at debug level, and a limit wait and
  its probe start from the same instant
  ([#1838](https://github.com/rysweet/amplihack-rs/issues/1838)).
- The unused `workflow_pull_rebase` name is removed
  ([#3062](https://github.com/rysweet/amplihack-rs/issues/3062)).
