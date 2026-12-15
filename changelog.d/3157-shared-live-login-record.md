### A shared record of each rotator's live login

#### Added

- `profile rotate`, `start` and `watch` take `--shared-live-dir DIR`, or
  `AMPLIHACK_ROTATE_SHARED_LIVE_DIR`. Each rotator writes its live login to a
  file of its own in DIR after each cycle and reads the other rotators' files
  once a cycle. A login live in another rotator ranks after every candidate
  with room, in the background watch's read order as well as in its decision,
  the way taken ahead of overflow and the lifetime preference, and the due
  swap's `wake:` line names the record when it decided the target. It is
  never left out: it is taken when no other candidate has room. A record that
  cannot be read counts as not live elsewhere, with a `skip:` line naming the
  file and the reason. A rotator started by autostart takes the setting from
  the launch's environment. Records do not expire: delete a stopped rotator's
  file by hand. Unset, nothing is read or written
  ([#3157](https://github.com/rysweet/amplihack-rs/issues/3157)).
