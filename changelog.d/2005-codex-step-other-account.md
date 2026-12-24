### A recipe's Codex step goes on under another account at a usage limit (#2005)

#### Added

- A recipe's Codex step that meets a usage limit, or whose account is out of
  credits, goes on under the Codex account with the most room, with its
  conversation. This applies when `CODEX_HOME` is an account under the Codex
  profiles root (`~/.codex-profiles`, or `CODEX_PROFILES_ROOT`). A step whose
  home is elsewhere, `~/.codex` included, stays where it is. The recipe log
  names the account left, the account taken and the reason.

#### Changed

- The auto-drive wait of such a step ends when the first of the accounts has
  room by its stated reset, not only the step's own.

#### Fixed

- `You've hit your usage limit`, the line Codex prints today, is read as a
  usage limit.

[#2005](https://github.com/rysweet/amplihack-rs/issues/2005)
