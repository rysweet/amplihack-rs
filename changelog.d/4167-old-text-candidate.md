### Profile rotation no longer returns to a login on older `/usage` text

Fixes [#4167](https://github.com/rysweet/amplihack-rs/issues/4167).

#### Fixed

- When the `claude` fallback gives a candidate figures older than the reading already held for it, `profile rotate` ranks and shows that login on the held reading with its age. If that login is chosen, the log says `reject: <name> text reading older than one already held` and the next candidate is considered. Before, the old figures could send a watch back to the login it had just left at its session limit. A direct reading still counts when it is lower, because an allowance can be reset in the middle of a week. When the live login cannot run and no candidate could be confirmed, older text counts as a failed read: the rotator can still move onto that login on its held reading, and the swap line ends with `unconfirmed (old text, reading <n>s old)`.
