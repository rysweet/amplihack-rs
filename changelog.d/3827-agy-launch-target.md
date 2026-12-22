### Antigravity CLI (`agy`) as an agent binary

#### Added

- `amplihack agy` starts Google's Antigravity CLI, and `agy` is a value of
  `AMPLIHACK_AGENT_BINARY` and `agent.binary`. Recipe agent steps, auto-mode
  and auto-drive run on it with the step's prompt, folder and model tier.
- An `amplihack agy` launch puts amplihack's session-start, tool and stop hooks
  in the workspace `.agents/hooks.json` and keeps any other hooks there.
  `amplihack install` writes them to agy's own hooks file when `agy` is on
  `PATH`, and `amplihack uninstall` takes them out.
- amplihack's listed skills and agents are available in an agy session. The
  launch adds `~/.amplihack/.claude` to agy's workspace.
- An agy quota stop is read as a usage limit with its kind and stated reset,
  and an auto-drive run waits for that reset.

See the [agy agent binary reference](https://github.com/rysweet/amplihack-rs/blob/main/docs/reference/agy-agent-binary.md)
and issue [#3827](https://github.com/rysweet/amplihack-rs/issues/3827).
