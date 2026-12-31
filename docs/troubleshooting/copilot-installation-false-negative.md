# Troubleshooting: Copilot CLI Installation False Negative

If npm reports success but `amplihack copilot` cannot launch, check which
executable the shell finds and whether it runs. A package can be installed
even when its executable is missing from the launcher's search path.

## Quick Diagnosis

Check amplihack's npm prefix directly. The launcher searches its `bin`
directory even when it is absent from `PATH`.

```bash
npm list -g --prefix ~/.npm-global @github/copilot
~/.npm-global/bin/copilot --version
command -v copilot
```

If you installed Copilot under another prefix, check `npm prefix -g`.
On Linux and macOS, add that prefix's `bin` directory to `PATH` in the
launching shell and verify the selected copy with `copilot --version`.

## Verification

Run `amplihack copilot` again. If it fails, compare the candidate paths
and rejection reasons in the launch report with the shell results.
A small Node loader can be valid. Its size alone cannot tell you whether
the installation succeeded.

If the version probe fails, check [Node.js compatibility](node-version-copilot-cli.md).
A timeout or a process killed by a signal calls for checking host resources
before reinstalling. See [Launch target resolution](../LAUNCH_TARGET_RESOLUTION.md)
for how the launcher distinguishes a missing binary from a failed probe.
