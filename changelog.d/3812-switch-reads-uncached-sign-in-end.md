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
  A login in the auto-switch exclude list is not read, nor is any login
  when that list cannot be read. A kept failed read is not run again by the
  switch until the login file changes; `profile usage --sign-in-ends` reads
  it again. The end is used only when the login file is unchanged once the
  lock is held.
  A read that gives no end does not refuse: the switch goes on and says in
  one line on stderr and in the rotate log that the end was not checked,
  naming the cause. No such line is written when the target turns out to be
  the live login.
- The host process table strace check now runs `strace -y`, so a name read
  relative to a `/proc` handle, a reopened `/proc` handle and `fchdir` into
  `/proc` are checked. Only in the `profile switch` check may a process
  running `bwrap` open `/proc` with `O_PATH`, including when `strace`
  splits that open into two lines.
  ([#3812](https://github.com/rysweet/amplihack-rs/issues/3812))
