### Print-mode steps no longer wait on the resume hooks

#### Fixed

- `amplihack-hooks move-resume` and `limit-resume` end at once, with exit 0
  and a `watch-lost` line with `not-interactive`, when the Claude Code
  session that ran them is not interactive. Claude Code in print mode does
  not exit until its async hooks end, so since 1.2.354 every `claude -p`
  step stayed open after its turn. The hooks read the session's own Claude
  process: `-p` or `--print` on its command line, or a
  `CLAUDE_CODE_ENTRYPOINT` that starts with `sdk`, means a print step, and
  a session whose kind cannot be read counts as one. Interactive sessions
  wait as before.
