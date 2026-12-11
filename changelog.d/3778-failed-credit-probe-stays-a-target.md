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
