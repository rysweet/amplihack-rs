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
  holds. The capacity line counts it in `N` with no headroom, not usable and
  with no rise in use, and the runway gives back its week at that time when
  it falls in the next 24 hours. Before, such a login was listed as unknown
  once its kept reading was more than 300 seconds old.
- The runway comes from the counted figures unless a login counted from an
  older reading had headroom in it; then it comes from the newest entry
  within six hours that read every login, as before. The rotator writer is
  named `rotate cycle`. `rotate status` still reads only the history, the
  weights file and the auto-switch config, and `profile usage` output is
  unchanged ([#3717](https://github.com/rysweet/amplihack-rs/issues/3717)).
