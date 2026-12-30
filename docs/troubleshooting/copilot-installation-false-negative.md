# Troubleshooting: Copilot CLI Installation False Negative

If npm reports success but `amplihack copilot` cannot launch, check which
executable the shell finds and whether it runs. A package can be installed
even when its executable is missing from the launcher's search path.

## Quick Diagnosis

Run these checks in the shell that launches amplihack.

```bash
npm list -g @github/copilot
npm prefix -g
command -v copilot
copilot --version
```

On Linux and macOS, compare the path from `command -v` with the `bin`
directory under the npm prefix. If that directory is missing from `PATH`,
add it in the shell that starts amplihack. A child process cannot update
its parent's environment.

## Verification

Run `amplihack copilot` again. If it fails, compare the candidate paths
and rejection reasons in the launch report with the shell results.
A small Node loader can be valid. Its size alone cannot tell you whether
the installation succeeded.

If the version probe fails, check [Node.js compatibility](node-version-copilot-cli.md).
A timeout or a process killed by a signal calls for checking host resources
before reinstalling. See [Launch target resolution](../LAUNCH_TARGET_RESOLUTION.md)
for how the launcher distinguishes a missing binary from a failed probe.
