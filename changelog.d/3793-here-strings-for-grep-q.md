### Recipe checks no longer misread captured text under pipefail

#### Fixed

- Under `set -o pipefail`, a check of the form `printf ... | grep -q` could
  report a line that is present as missing: grep exits at its first match,
  the writer gets SIGPIPE and the pipeline returns 141. The tests in
  `amplifier-bundle/recipes/tests/` and the recipe steps that run under
  pipefail (`code-atlas.yaml` ensure-label, `push-failure-recovery.yaml`
  push_recovery_result and `workflow-publish.yaml` step-15-commit-push) now
  pass the text to grep as a here-string. This includes the ESC-byte check
  in `test-default-workflow-reliability.sh`, which the race could otherwise
  pass with an ESC byte present
  ([#3793](https://github.com/rysweet/amplihack-rs/issues/3793)).
- `test-issue-2186-expected-checks.sh` gains a section that runs `has_line`
  and `has_prefix` on a text longer than 64 KiB and checks that an absent
  line is still reported absent.
