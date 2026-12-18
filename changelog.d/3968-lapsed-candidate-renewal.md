### A candidate whose token lapses during a rotate cycle is renewed, not passed over

#### Fixed

- The rotate cycle checked whether a candidate's token had lapsed against
  its own clock, in whole seconds, taken once before it read the candidates.
  The identity read checks against the clock at the moment of the read. A
  token that lapsed in between was neither renewed nor read: the login was
  skipped as `no account` with a `token expired` alert. Such a login now gets
  the same one renewal, through the existing refresh under its lock, and is
  read again in the same cycle. The live login and a leased, hosting, parked,
  session-running or excluded login are still never renewed by this step. A
  renewal the token server rejects, or a lapsed login with no refresh token,
  leaves the login out as `needs sign-in`; any other failure leaves it out as
  `no account` with the refresh's reason. At most one refresh is sent per
  folder per cycle. Before this change the next cycle already renewed such a
  login, so the change saves one cycle; it does not account for the
  exclusion across many cycles reported in
  [#3968](https://github.com/rysweet/amplihack-rs/issues/3968), which
  remains open.
