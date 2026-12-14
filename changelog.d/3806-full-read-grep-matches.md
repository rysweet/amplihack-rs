### Shell checks no longer misread piped text under pipefail

#### Fixed

- Under `set -o pipefail`, a check that pipes a writer into `grep -q` could
  report a line that is present as missing: grep exits at its first match,
  the writer gets SIGPIPE and the pipeline returns 141. The sites named in #3806
  now let grep read the whole text. The `printf` and `echo` forms in
  `amplifier-bundle/tools/*.sh` and `tests/*.sh` that run under pipefail
  pass the text as a here-string. The `git worktree list`,
  `git for-each-ref` and `grep -A`/`grep -B` pipes in five recipe test
  suites capture the writer's output first and then match it
  ([#3806](https://github.com/rysweet/amplihack-rs/issues/3806)).
- In `test-foreign-worktree-deconflict.sh` and
  `test-issue-840-worktree-leak-proof.sh`, a git failure while listing
  worktrees no longer reads as "not checked out" or "pruned". The worktree
  helpers return 2 for it, and new checks cover that case.
- New `tests/issue_3806_full_read_matches.sh` runs `build_mentions_allowed`
  on lists larger than 64 KiB 20 times, and checks
  `hook_repair_refusal_check` and the SHA-shape check in
  `verify_pushed_ref.sh`. CI runs it.
