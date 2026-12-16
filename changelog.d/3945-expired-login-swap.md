### An expired but refreshable login no longer stops a rotator swap

#### Fixed

- A swap refreshes an expired outgoing or incoming login once, through the
  existing refresh under its lock, and then reads the identity. In the scan of
  other profiles, an expired login with a record lets the record claim; one
  with no record is refreshed once and read; a rejected refresh, or an expired
  login with no refresh token, claims nothing. The scan a swap makes when the
  live login's sign-in has ended does the same. A lent or hosting folder is
  still never refreshed. Any other failed read still stops the swap, and the
  refusal now names the profile
  ([#3945](https://github.com/rysweet/amplihack-rs/issues/3945)).
