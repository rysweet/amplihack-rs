### The rotator checks the shared live logins once more before it swaps

Fixes [#4185](https://github.com/rysweet/amplihack-rs/issues/4185).

#### Fixed

- With `--shared-live-dir` set, `profile rotate` lists the other rotators'
  records once more under the rotate lock, directly before a swap. If the
  target has become live elsewhere since the previous listing, the rotator
  takes another login that a read in the same cycle confirmed has room, and
  logs `revalidate: target <name> now live elsewhere; reconsidered`. Without
  such a login the swap goes ahead as planned. It makes no further usage read.
