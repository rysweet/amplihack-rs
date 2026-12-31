# Recipe Discovery Troubleshooting

## Overview

Recipe Runner includes enhanced discovery diagnostics to help troubleshoot
recipe loading issues, especially in subprocess isolation environments like
`/tmp` clones.

## Features

### Search priority

An explicit directory limits `amplihack recipe list` to that directory.
With a selected bundle, the default list uses its `amplifier-bundle/recipes`.
Otherwise the search order is:

1. `amplifier-bundle/recipes` at the repository root
2. `$AMPLIHACK_HOME/amplifier-bundle/recipes`
3. `~/.amplihack/.claude/recipes`
4. `amplifier-bundle/recipes` under the working directory
5. `src/amplihack/amplifier-bundle/recipes` under the working directory
6. `.claude/recipes` under the working directory

### Inspect a directory

To isolate a directory, pass its path explicitly:

```bash
amplihack recipe list ./amplifier-bundle/recipes --verbose
```

### Installation Verification

Check if global recipes are properly installed:

```bash
amplihack recipe list ~/.amplihack/.claude/recipes --verbose
```

If the list is empty, verify that `~/.amplihack/.claude/recipes/` contains
recipe YAML files.

## Common Issues

### Issue: "No recipes discovered" when running from different directory

**Symptom**: `amplihack recipe list` returns empty when running from a project
other than amplihack's own repo.

Check whether the original directory supplied the only copy. Point
`AMPLIHACK_HOME` at the root containing `amplifier-bundle/recipes` or
install the bundle for use outside the checkout.

### Issue: "No recipes discovered" in /tmp clone

**Symptom**: `amplihack recipe list` returns empty in subprocess isolation.

**Cause**: Global recipes not installed at `~/.amplihack/.claude/recipes/`.

**Solution**: Verify global installation exists:

```bash
ls ~/.amplihack/.claude/recipes/*.yaml 2>/dev/null || echo "No global recipes found"
```

If missing, re-run the amplihack installer:

```bash
amplihack install
```

### Issue: Wrong recipe version loaded

`amplihack recipe run <name>` uses the first matching file in search order.
`amplihack recipe list` shows the last parsed recipe with that name, which
may be a different file. Pass a path to `amplihack recipe run` to choose the file.

## Related Documentation

- [Recipe Quick Reference](../reference/recipe-quick-reference.md) — CLI cheat sheet
- [Recipe CLI Examples](recipe-cli-examples.md) — real-world usage
- [Recipe Execution Flow](../concepts/recipe-execution-flow.md) — how recipes execute
- [Recipe Resilience](../concepts/recipe-resilience.md) — error handling in recipes
