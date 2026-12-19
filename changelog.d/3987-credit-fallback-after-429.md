### The credit fallback is taken when the live login's read fails at its limit

Part of [#3987](https://github.com/rysweet/amplihack-rs/issues/3987).

#### Fixed

- With no plan login with room, the rotator takes the `--credit-fallback`
  profile when the live login's read fails (for example with HTTP 429) and
  its last good reading shows the session, the all-models week or a counted
  model's week at 100%, or a step's limit record for it stands. Before, the
  failed read left its room unknown and the host waited for a plan reset.
  The taken line names the reason.
- A live login with unknown room, no standing record and no full last
  reading keeps the old line and decision.
- A plan login the cycle did not read, kept from a stored reading whose week
  of a counted model is at 100% until a reset still ahead, no longer keeps
  the fallback out as unknown room. A login with no stored reading, or whose
  stored windows have reset, stays unknown.
- With a session running in the credit fallback's folder, a cycle that
  would take the fallback but for that session points new launches at it
  through the default pointer (#3733).
  No login file is moved, so the running session keeps working. Sessions
  already running on the login in `~/.claude` stay on it.
- The rotator's pointer to the credit fallback ends at the first cycle that
  no longer wants it, even when that cycle makes no move: for example when a
  plan login has room while the live login's read still answers 429. Before,
  new launches stayed on credits until the next swap.
  The rotate log says so in one line.
- Where the process table cannot be read, the credit fallback gets no
  pointer, since every profile then counts as in use.
