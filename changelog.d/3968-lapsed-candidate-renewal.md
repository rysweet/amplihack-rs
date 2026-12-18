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
  `no account` with the refresh's reason. The identity step renews a folder
  at most once per cycle; a login left out as `no account` may get one more
  refresh from that cycle's usage read. Before this change the next cycle renewed such a login
  and had it among the candidates again, with no alert and no skip line, so
  the rotate log showed its return only as its entry on the cycle line. A
  watch cycle that settles before it reaches the login decides on the
  reading it kept of it, shown as `cached=<n>s`, as for any candidate the
  walk does not reach
  ([#3968](https://github.com/rysweet/amplihack-rs/issues/3968)).
