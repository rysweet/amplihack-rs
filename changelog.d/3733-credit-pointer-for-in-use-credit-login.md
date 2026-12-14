### New launches use an in-use credit login when the live login is spent

#### Fixed

- When the live login has no room (a reading at 100% or a block), the
  overflow rule finds no credit login it may take, and exactly one usable
  credit login is kept out only by a session running from its own folder,
  `profile rotate` now writes the default pointer naming that credit login
  and logs one ALERT line. The pointer is written only when the overflow
  rule would move onto that login were it free, so the overflow wait and
  the other overflow rules apply to it as to a free credit login. A credit
  login with a block, an auto-switch hold, or a sign-in that has ended or
  ends inside the margin is not usable. Before, the rotator stayed on the
  spent login and every new launch stopped. No login file moves, and the
  running session keeps its login
  ([#3733](https://github.com/rysweet/amplihack-rs/issues/3733)). With two
  or more such credit logins no pointer is written
  ([#3880](https://github.com/rysweet/amplihack-rs/issues/3880)).
- Recipe steps take this pointer, but only while the rotator's record beside
  the pointer (a file only the rotator writes, not the shared ledger) says
  the rotator wrote it, and only when they inherit no `CLAUDE_CONFIG_DIR`
  set by a person or a pinned launch. A pointer a person set is still skipped by recipe
  steps (#3406), and is never changed or cleared by the rotator. The
  usage-limit wait of any launch on this pointer, interactive or recipe,
  watches `~/.claude`, not the credit login.
- The rotator clears the pointer at its next move (a swap, or a stay on a
  live login with room), and also in any alerting cycle in which that credit
  login stops being usable, for example when it gets a block.
  `profile rotate status` prints a `credit pointer:` line naming the login
  while the rotator's record is in place.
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
- A session, weekly or spend limit a step meets on the credit login it was
  launched on through this pointer is booked on that credit login as a
  block, and its wait's `account=` names it. The block ends the pointer at
  the rotator's next alerting cycle. Before, the block went on the spent
  login in `~/.claude`, so the rotator kept pointing new launches at a
  credit login that no longer answered.
- A read of the pointer or of the rotator's record that fails is said in one
  line on standard error, and the pointer is then taken as a person's.
