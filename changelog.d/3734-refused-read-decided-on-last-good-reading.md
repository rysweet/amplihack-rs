### Decide a candidate whose usage read answers HTTP 429 on its last good reading, and read a credit login's /usage spend

#### Fixed

- A candidate whose usage read answered HTTP 429 is taken as a swap target on
  the reading the decision used, its last good reading, whether or not the
  swap is due. The data checks of the due-swap rule still apply: the reading
  is at most five hours old and later than the login's last departure, its
  per-model weeks are known with none at or above `--week-at`, and it shows
  no more use than the live login. Before, a swap that was not due rejected
  such a target with `reading unknown (HTTP 429)` and work stayed on overflow
  logins while plan logins had room. The live login is never decided on a
  last good reading.
- Once a usage read of a cycle answers HTTP 429, the cycle makes no further
  usage read: no target confirmation, no read of a credit login before a move
  onto it, and no read of a plan login whose stored reset has passed. A target
  it would have read is taken on the reading it holds under the same checks,
  or is unknown for the cycle. The next cycle reads as usual.
- The swap line of a target taken on its last good reading names when that
  reading was taken, as a UTC minute.
- A credit login's `/usage` text, which has an `Extra usage` spend section
  and no session or week line, now reads as `ok`, or `spend_limit` when the
  spend figure shows the limit reached, with no session or week figure.
  Before, every fresh read of such a login gave `unparsed`. Text that does
  not parse still gives `unparsed`.
