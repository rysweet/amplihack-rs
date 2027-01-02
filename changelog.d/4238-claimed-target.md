### Rotation continues after a duplicate account blocks a swap

#### Fixed

- If another profile claims the chosen login, `profile rotate` leaves it
  in place and tries the next eligible plan or credit fallback in the same
  cycle. One alert names the profiles. Rotation skips the conflict until
  a login file or account record changes. The cycle log, dry run and
  status show the reason.
