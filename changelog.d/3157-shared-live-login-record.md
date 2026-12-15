### A shared record of each rotator's live login

#### Added

- `profile rotate`, `start` and `watch` take `--shared-live-dir DIR`, or
  `AMPLIHACK_ROTATE_SHARED_LIVE_DIR`. Each rotator writes its live login to a
  file of its own in DIR as soon as the rotate lock is released after each
  cycle, and once when the watch starts. It reads the other rotators' files
  before a cycle's usage reads and, when the cycle's decision is a swap,
  again before the confirming read, and decides again when they changed in
  between. `--dry-run` reads them once. A login live in another rotator
  ranks after every other candidate of its kind, in its organisation group,
  with room (model room and a session below
  `--session-at`), in the background watch's read order as well as in its
  decision, the way taken ahead of overflow and the lifetime preference, and
  the due swap's `wake:` line names the record when it decided the target. It
  is never left out: it is taken only when no other candidate of the same
  kind, in the same organisation group, has room. An upgrade
  onto such a login, made while the live login still has room, is a stay. The
  record applies within the organisation group the target comes from. A
  record that cannot be read counts as not live elsewhere, with a `skip:` line
  naming the file and the reason, written once per change. The watch says at
  start whether the record is on, and `rotate status` prints the folder as
  `shared live dir:`. A rotator started by autostart takes the setting from
  the launch's environment. Records do not expire: delete a stopped rotator's
  file by hand. Unset, nothing is read or written
  ([#3157](https://github.com/rysweet/amplihack-rs/issues/3157)).
