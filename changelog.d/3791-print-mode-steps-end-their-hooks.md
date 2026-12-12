### Print-mode steps no longer wait on the resume hooks

#### Fixed

- `amplihack-hooks move-resume` and `limit-resume` end at once, with exit 0
  and a `watch-lost` line with `not-interactive`, when the Claude Code
  session that ran them is not interactive. Claude Code in print mode does
  not exit until its async hooks end, so since 1.2.354 every `claude -p`
  step stayed open after its turn. `-p` or `--print` on the command line
  of the session's Claude process (found by the same rule `amplihack agent`
  uses, so a `node`-hosted Claude Code counts), or a `CLAUDE_CODE_ENTRYPOINT`
  in the hook's own environment that starts with `sdk`, means a print step,
  and a session whose kind cannot be read counts as one. Interactive
  sessions wait as before
  ([#3791](https://github.com/rysweet/amplihack-rs/issues/3791)).
