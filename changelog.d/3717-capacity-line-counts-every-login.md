### Count every login from its last good reading on the rotate status capacity line

#### Fixed

- The `capacity:` line of `amplihack profile rotate status` counts every
  login the newest usage history entry names, not only the logins that
  entry read. A login the entry did not read counts from its newest good
  reading in an earlier entry, with that reading's figures. The line says how
  many logins were counted that way and how old the oldest such reading is
  (`K from older readings (oldest <age> old)`), and no longer reports them
  as left out of the cycle. A login with no good reading, or whose newest
  reading is from a week that has since reset, still counts as unknown and
  is in no figure. Before, a cycle that read 15 of 47 logins gave
  `of 15` on the line.
- A login the rotator skips because its week is spent until a stated reset
  is recorded in the usage history under a new `spent` key, with the time
  its last spending window resets and the all-models week it then still
  holds. The capacity line counts it in `N` with no headroom and not
  usable, and the runway gives back its week at that time when it falls in
  the next 24 hours. The rate keeps the rise its readings in the window
  showed while it was read and adds none after its last reading, so marking
  a login spent does not lengthen the runway. A login above
  `--target-week-max`, which the rotator also skips as spent, counts with
  no headroom. Before, such a login was listed as unknown once its kept
  reading was more than 300 seconds old.
- The runway comes from the counted figures unless a login counted from an
  older reading had headroom in it, or the newest entry is a rotator cycle
  that left out a login now unknown; then it comes from the newest entry
  that read every login, within six hours. That is the newest entry itself
  when it is a `profile usage` line with a failed read, which gives the
  runway of the logins it read, as before. The rotator writer is named
  `rotate cycle`. `rotate status` still reads only the history, the
  weights file and the auto-switch config, and `profile usage` output is
  unchanged ([#3717](https://github.com/rysweet/amplihack-rs/issues/3717)).
