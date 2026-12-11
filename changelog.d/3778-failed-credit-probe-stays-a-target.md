### A credit login whose usage probe failed stays an overflow target

#### Fixed

- A credit login whose usage probe failed is no longer left out of the
  move onto overflow. Such a login often has extra usage on, and its usage
  answer then carries no session or week window, so the probe has no room
  figure to report. The call made before the move decides, as the rule of
  [#3627](https://github.com/rysweet/amplihack-rs/issues/3627) says: an
  accepted call moves onto the login, and a declined call passes it over
  for the next credit login. A spent host now moves onto credits instead of
  staying put
  ([#3778](https://github.com/rysweet/amplihack-rs/issues/3778)).
- The API key's failed probe still leaves it out, and plan logins are
  unchanged.

#### Added

- The rotate log now gives the reason a marked credit login's usage probe
  failed, in one line after the cycle line:
  `probe: credit login <name> failed: <reason>`, for example
  `direct read: usage credits on`. The line is written when the login first
  reads failed and again when the reason changes; a reading that succeeds
  ends the run. Before, the reason went only to `rotate.err`, and the cycle
  line showed `<name>:failed`
  ([#3778](https://github.com/rysweet/amplihack-rs/issues/3778)).
