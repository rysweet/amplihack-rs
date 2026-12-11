### Record why a login stops being signed in

#### Fixed

- When the token server rejects the refresh of a stored login, the
  `needs sign-in` alert keeps the `error` value of the server's JSON answer,
  such as `invalid_grant`, with the HTTP status and the UTC time of the
  refusal: `; error <value>; refused at <time>` comes before the
  `expiresAt` part. The live `~/.claude` refresh line gets the same parts
  and names the live profile: `; profile <name>`. The refusal time is read
  on the refresh's own clock.
  Only that value is kept: a JSON string, reduced to printable ASCII other
  than `"` and `\`, trimmed and cut to 64 characters, and left out when
  nothing remains. No token, no other field and no other part of the answer
  is logged or stored. The reason text and `profile usage` are unchanged.
- A rotate cycle writes one ALERT when a stored profile's login file goes
  from an OAuth login to one without OAuth tokens between two cycles while
  no swap ran: `ALERT: profile <name> login changed outside amplihack`,
  with the file's modification time in UTC, its size before and after, and
  the `amplihack profile login <name>` command. Each cycle keeps the
  reading of every login file in the rotate ledger's new `login_files`
  field: whether it holds OAuth tokens, its size, its modification time and
  where it is. Only metadata and the presence of keys are read. A file
  amplihack wrote never gives the ALERT, and the first cycle with no record
  writes none. A record that cannot be saved is logged as
  `skip: login file record not saved; a login-changed ALERT may repeat`.
  The record holds at most 64 profiles, and a cycle with more writes one
  line with the number left out. A damaged entry in the record is dropped
  when the ledger loads, with one log line, and never makes the rotate
  ledger unreadable.
- The `profile verify` reference and the rotation how-to say that account
  comparison cannot tell shared grants apart, and that an `invalid_grant`
  value in the alert is the sign of a retired refresh token
  ([#3748](https://github.com/rysweet/amplihack-rs/issues/3748)).
