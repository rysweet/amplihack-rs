# Feature: Actionable npm Installation Error Messages

Clear, structured error messages when npm package installation fails or times out.

## Timeout during installation

The CLI allows 300 seconds for `npm install`. Optional dependencies for other platforms can stall npm. The error names the package, the time limit and the manual command. For example,

```text
npm install timed out for package '@github/copilot' after 300s.
This is often caused by npm hanging on cross-platform optional deps.
Try running manually:
  npm install -g --prefix /example/prefix --omit=optional --ignore-scripts @github/copilot
```

Use the prefix and package from your error message.

## Non-zero exit

The message includes the exit code, or `unknown` if npm exited without a code. It prints the manual command and suggests checking the npm logs if the problem persists.

## Platform binary warning

The bootstrap installs the Copilot native package separately for supported platforms. If that step fails, it prints a warning and continues because recent Node.js versions may support the JavaScript fallback.

## Related

- [Copilot npm Hang on WSL/Linux](../troubleshooting/copilot-npm-hang-wsl-linux.md) — Troubleshooting stalled installs
- [Copilot Installation Reporting](copilot-installation-reporting.md) — Accurate install status reporting
- [Bootstrap Parity](../concepts/bootstrap-parity.md) — How the Rust CLI handles first-install setup
