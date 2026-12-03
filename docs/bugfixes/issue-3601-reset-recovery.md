# Reset recovery and process evidence for issue #3601

Before a capacity alert or an above-threshold plan fallback, the rotator
rereads plan logins whose stored reset has passed. This also applies when
the live probe failed and no credit login is available. A successful reread
can restore a target, but a move caused by a failed live probe remains
subject to the consecutive-failure count, post-swap hold and home-key rule.
A failed reread establishes no capacity and is attempted once per cycle.

The above-threshold fallback diagnostic uses credit availability from the
overflow decision. Eligible credit deferred by the reset wait or another
overflow rule produces `credit move deferred by overflow policy`.
Unavailable credit produces `no credit login was usable`. Both are followed
by `plan target at or above --session-at`. A session on a credit login also
produces `credit logins unavailable (session running): <profiles>`.
Restart running rotators after installation.

Parallel probes record their usage in sequence within the process. This
prevents concurrent recorders from competing for the same state lock and
discarding successfully read usage as busy. Other processes still use the
existing bounded file lock. Probe requests remain concurrent.

## Limit of historical attribution

The [issue report](https://github.com/rysweet/amplihack-rs/issues/3601)
records observation times and executable names, with placeholders for the
process IDs. It provides no command-line, parent-process or internal-marker
capture tied to those observations. The
[implementation report](https://github.com/rysweet/amplihack-rs/pull/3615#issuecomment-7380153082)
explicitly distinguishes the synthetic fixtures from identification of
the exited historical processes. Usage probes, control probes, accepted-call
checks and recognised profile readers are demonstrated possible causes;
none has been established as the cause of those particular observations.

No process capture survives from the incident, and the processes have exited.
The maintainer accepted deferring historical attribution for this change;
the fixtures establish the helper causes they reproduce.

The current session-exclusion record includes the process ID and executable,
without its parent or start time. [Follow-up #3624](https://github.com/rysweet/amplihack-rs/issues/3624)
tracks retaining that evidence for future observations. That work is separate
from this change. No real login, authentication file or running rotator was
inspected.
