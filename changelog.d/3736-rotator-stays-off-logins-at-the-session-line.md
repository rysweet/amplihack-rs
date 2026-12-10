### Keep a rotator off logins at or above the session line while the live login can still run

#### Fixed

- A live credit login at a threshold now moves only to a credit login
  below `--session-at`. With none, it stays on credits, and the cycle's
  `overflow: staying on` line says it is at a threshold. Before, release
  1.2.331 left it for a plan login at or above the line, such as one at
  98% session.
- A week at a threshold, all-models or per-model, no longer makes a live
  credit login one that cannot run. Only a declined call does.
- A plan-room move no longer goes to a login at or above `--session-at`
  with more session use than the live plan login, while the live login can
  still run. Before, a login at 98% session moved to one at 99%.
  The `ALERT no-capacity` line names each login left out this way, and
  such a login still holds the API key, so the live login is not moved
  onto the API key in its place.
