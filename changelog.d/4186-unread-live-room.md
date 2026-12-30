### The rotation ledger distinguishes a failed usage read from a limit

Fixes [#4186](https://github.com/rysweet/amplihack-rs/issues/4186).

If the usage read of the live plan login fails and that login met no limit
in the cycle, the rotator omits `last_cycle.live_room`. A limit event on
that login makes the rotator record `false` even when the reading shows room.
