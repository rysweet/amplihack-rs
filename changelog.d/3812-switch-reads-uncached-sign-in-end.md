### `profile switch` refuses a login whose sign-in end has passed even when that end was never cached

#### Fixed

- `profile switch <name>` refused a login whose sign-in end had passed only
  when that end was already in the cache. When the cache has no end for
  `<name>`, the switch now runs `claude auth status` once for its login,
  before it takes the lock, and refuses a passed end as the rotator would.
  The login is read in its profile folder. A switch to the live login
  moves nothing, so no end is read for it. An API-key profile has no sign-in end,
  so it is not read and no line is logged for it, whether or not it has a
  login file. A subscription login with no login file runs no `claude` and
  is reported with the cause `no login file`.
  A read that gives no end does not refuse: the switch goes on and says in
  one line on stderr and in the rotate log that the end was not checked,
  naming the cause.
- The host process table strace check now runs `strace -y`, so a name read
  relative to a `/proc` handle, a reopened `/proc` handle and `fchdir` into
  `/proc` are checked. Only a process running `bwrap` may open `/proc` with
  `O_PATH`.
  ([#3812](https://github.com/rysweet/amplihack-rs/issues/3812))
