# Feature: Accurate Copilot CLI Installation Reporting

Clear and accurate installation status reporting for GitHub Copilot CLI.

## Overview

`amplihack copilot` can install the `copilot` executable through npm. An npm error and a failure to launch an installed executable have different causes.

## Use Cases

### Fresh Installation

First-time users installing Copilot CLI:

```bash
$ command -v copilot
# No output when the executable is missing.
$ amplihack copilot
📦 Installing copilot via npm package @github/copilot...
```

### CI/CD Integration

Automated environments can trust the exit code:

```bash
# Install and launch Copilot CLI
amplihack copilot || {
    echo "Installation or launch failed"
    exit 1
}
```

### Troubleshooting

Clear messaging helps diagnose real installation failures:

```bash
# If npm install fails (network issue, permissions, etc)
$ amplihack copilot
npm install failed for package '@github/copilot' (exit code: 1).
Try running manually:
  npm install -g --prefix /example/prefix --omit=optional --ignore-scripts @github/copilot
```

## Technical Details

### Installation Verification

The bootstrap puts its bin directory on `PATH` and removes stale npm temporary directories before installing `@github/copilot`. It checks the npm result. The separate native package install can warn without failing the base installation because Copilot may have a JavaScript fallback.

Use `command -v copilot` in the shell that starts the CLI. A successful npm exit alone cannot tell you which executable that shell will select.

## Troubleshooting

If you see installation failures:

1. **Check npm**: Ensure npm is installed and accessible
2. **Check permissions**: Global npm installs require write access
3. **Check network**: npm needs to download packages
4. **Check logs**: Use the prefix and package in the [npm installation error](npm-install-error-messages.md).

See Copilot Installation Troubleshooting for detailed solutions.

## Related Features

- Copilot CLI Integration - Complete Copilot support
- Interactive Installation - Full setup wizard
