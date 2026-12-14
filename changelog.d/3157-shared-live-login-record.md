### A shared record of each rotator's live login

#### Added

- `profile rotate`, `start` and `watch` take `--shared-live-dir DIR`, or
  `AMPLIHACK_ROTATE_SHARED_LIVE_DIR`. Each rotator writes its live login to a
  file of its own in DIR after each cycle and reads the other rotators' files
  once a cycle. A login live in another rotator ranks after any otherwise
  equal candidate. It is never left out. A record that cannot be read counts
  as not live elsewhere. Unset, nothing is read or written
  ([#3157](https://github.com/rysweet/amplihack-rs/issues/3157)).
