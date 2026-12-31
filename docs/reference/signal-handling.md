# Signal Handling and Exit Codes — Reference

How `amplihack` handles SIGINT, SIGTERM, and SIGHUP when a child process
(claude, copilot, codex, amplifier) is running, and what exit code is returned
in each case.

## Contents

- [Signal handler registration](#signal-handler-registration)
- [Exit code contract](#exit-code-contract)
  - [SIGINT — Ctrl-C](#sigint-ctrl-c)
  - [Normal child exit](#normal-child-exit)
  - [Signal-killed child (no exit code)](#signal-killed-child-no-exit-code)
- [Python launcher parity](#python-launcher-parity)
- [Parity test coverage](#parity-test-coverage)
- [Related](#related)

---

## Signal handler registration

On Unix, when `amplihack` starts a tool subprocess it immediately registers handlers for
three signals on the parent process:

| Signal  | Number | Trigger                          |
|---------|--------|----------------------------------|
| SIGINT  | 2      | Ctrl-C in an interactive terminal |
| SIGTERM | 15     | `kill <pid>` or system shutdown  |
| SIGHUP  | 1      | Terminal closed / session end    |

All three handlers set a shared `AtomicBool` flag (`shutdown`). The launcher
main loop polls this flag every 50 ms. When the flag becomes `true`, the loop
terminates the child with `ManagedChild::terminate` and exits with code 0.

```rust
// crates/amplihack-cli/src/signals.rs
pub fn register_handlers() -> Result<Arc<AtomicBool>> {
    let shutdown = Arc::new(AtomicBool::new(false));
    for sig in [SIGINT, SIGTERM, SIGHUP] {
        signal_hook::flag::register(sig, Arc::clone(&shutdown))?;
    }
    Ok(shutdown)
}
```

---

## Exit code contract

### SIGINT — Ctrl-C

When the user presses Ctrl-C (or any other event delivers SIGINT to
`amplihack`), `amplihack` exits **0**.

```sh
# User presses Ctrl-C mid-session
amplihack claude
^C
echo $?
# 0
```

This mirrors the Python launcher's `signal_handler`, which catches SIGINT and
calls `sys.exit(0)` unconditionally.

### Normal child exit

When the child process exits on its own, `amplihack` propagates the child's
exit code:

| Child exit code | `amplihack` exit code |
|-----------------|----------------------|
| 0               | 0                    |
| 1               | 1                    |
| N (any integer) | N                    |

```sh
amplihack claude --print "exit successfully"
echo $?
# 0

amplihack claude --print "trigger an error"
echo $?
# 1  (if claude exits 1)
```

### Signal-killed child (no exit code)

On Unix, when the launcher observes a child killed by SIGINT, it returns
**0**. For any other signal, it prints the signal name to stderr and returns
**128 + the signal number**. For example, a child that aborts with SIGABRT
(signal 6) gives exit code 134. This differs from a shutdown signal received
by the parent, which requests a graceful stop.

If the platform supplies neither a numeric exit code nor a signal, the
launcher returns 0.

---

## Python launcher parity

The Rust and Python launchers agree on SIGINT exit code behavior:

| Scenario                          | Python exit code | Rust exit code |
|-----------------------------------|-----------------|----------------|
| User presses Ctrl-C               | 0               | 0              |
| Child exits normally (code 0)     | 0               | 0              |
| Child exits normally (code N)     | N               | N              |
| Child killed by SIGINT (no code)  | 0               | 0              |

**Python mechanism:** The SIGINT handler calls `sys.exit(0)`.

**Rust mechanism:** `signals::register_handlers()` sets an `AtomicBool` on
SIGINT. `wait_for_child_or_signal()` detects the flag and returns `Ok(0)`.
If only the child receives SIGINT, `exit_code_for_status` returns 0.

---

## Parity test coverage

Two parity scenarios verify SIGINT exit code behavior. Both use a stub
`claude` binary that runs `kill -INT $$`:

| Scenario file             | Test name                     | Tier |
|---------------------------|-------------------------------|------|
| `tier5-gap-tests.yaml`    | `gap-launch-sigint-exit-code` | 5    |
| `tier7-launcher-parity.yaml` | `gap-sigint-exit-code`     | 7    |

Run the native integration tests to verify behavior:

```sh
cargo test -p amplihack --test integration cli_launch:: --locked
cargo test -p amplihack --test integration no_python_probe:: --locked
```

Expected result: the Rust launcher preserves the documented SIGINT behavior and
does not require Python for the tested paths.

---

## Related

- [Launch Flag Injection](./launch-flag-injection.md) — How the child command line is assembled before spawn
- [Environment Variables](./environment-variables.md) — Variables propagated into the child process
- [Parity Test Scenarios](./parity-test-scenarios.md) — Full list of tier5 and tier7 cases
- [Run amplihack in Non-interactive Mode](../howto/run-in-noninteractive-mode.md) — CI usage where SIGINT behavior matters
