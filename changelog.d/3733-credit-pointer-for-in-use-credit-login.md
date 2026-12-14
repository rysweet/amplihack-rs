### New launches use an in-use credit login when the live login is spent

#### Fixed

- When the live login is full or blocked (no room: at 100%, spend-blocked or
  unread; a fresh reading past the threshold but below 100% does not count),
  no plan login has room, and the
  only usable credit login has a session running from its own folder,
  `profile rotate` now writes the default pointer naming that credit login
  and logs one ALERT line. Before, it stayed on the spent login and every new
  launch stopped. No login file moves, and the running session keeps its
  login ([#3733](https://github.com/rysweet/amplihack-rs/issues/3733)).
- Recipe steps take this pointer, but only while the rotator's ledger says
  the rotator wrote it. A pointer a person set is still skipped by recipe
  steps (#3406), and is never changed or cleared by the rotator. The
  usage-limit wait of any launch on this pointer, interactive or recipe,
  watches `~/.claude`, not the credit login.
- The rotator clears the pointer at its next move (a swap, or a stay on a
  live login with room), and also in any alerting cycle in which that credit
  login stops being usable, for example when it gets a spend block.
- A launch on the rotator's pointer does not pin the credit login for what it
  starts. A nested launch resolves its profile again, and once the rotator
  has cleared the pointer it runs on `~/.claude`.
- `profile switch` and `profile switch --none` clear the rotator's record of
  the pointer, so a pointer a person writes is never taken for the
  rotator's, even when it names the same credit login. `--none` removes the
  pointer but does not stop the rotator: while the case still holds, its
  next alerting cycle writes the pointer again. To keep new launches off the
  credit login, set the pointer to another profile or stop the rotator.
- A step on `~/.claude` already in a usage-limit wait when the rotator writes
  the pointer ends that wait `credit pointer` and runs again on the credit
  login. A step whose attempt already ran on the pointer and met a limit
  there is not sent back to it by the same pointer.
- A limit a step meets on the credit login it was launched on through this
  pointer is booked on that credit login, and its wait's `account=` names
  it. Before, the block went on the spent login in `~/.claude`, so a spend
  block on the credit login was never written and the rotator kept pointing
  new launches at a credit login that no longer answered.
