### The rotator moves off a live login it cannot read when its last reading was near the session line

Fixes [#3702](https://github.com/rysweet/amplihack-rs/issues/3702).

#### Fixed

- A live login whose usage read fails (for example with `HTTP 429`) while
  its last known session reading is within `--margin` of `--session-at`
  now makes a swap due at once. The target is confirmed by a fresh reading
  as for any due swap, and a login below the session line is preferred.
- The cycle line and the swap line keep the live login's last reading,
  with its age, while its session window can still be open, not only for
  300 seconds.
- A rotator restarted while its live login refuses reads takes that
  login's newest usage-history entry, up to five hours old, as its last
  known reading, so the swap rule and the cycle line still apply. When the
  login's stored reading shows that the entry's session window has reset,
  the entry is not used.
- The live re-read sends no request when the rotator's own stored direct
  reading is newer than the measurement.
- On a plan login, a spend message that states a window's reset records
  and names that window (session or week).

#### Changed

- An outlook swap made because the live login is unknown near the line
  now takes precedence over the failed-probe target and its damping. The
  failed-probe rules' no-capacity ALERT still stands.
