# Recipe Discovery Troubleshooting

## Overview

Recipe Runner includes enhanced discovery diagnostics to help troubleshoot recipe loading issues, especially in subprocess isolation environments like /tmp clones.

## Features

### Search order

An explicit directory limits `recipe list` to that directory. With a selected
bundle, the default listing shows only that bundle's recipes. A named run
checks the selected bundle first. If it finds no matching recipe, it tries
the user directory, the repository bundle and then the three working-directory locations below.
Nested recipes stay within the selected bundle.

Without a selected bundle the CLI searches in this order, skipping duplicates.

1. The repository's `amplifier-bundle/recipes/`
2. The bundle under `AMPLIHACK_HOME`, when available
3. `~/.amplihack/.claude/recipes/`
4. `amplifier-bundle/recipes/` under the working directory
5. `src/amplihack/amplifier-bundle/recipes/` under the working directory
6. The working directory's `.claude/recipes/`

A named run uses the first matching file, skipping incompatible smart-orchestrator recipes. The list command displays the last parsed definition for each name.

### Debug Logging

Inspect the available recipes or restrict the listing to one directory to check what it supplies.

```bash
amplihack recipe list --verbose
amplihack recipe list ./amplifier-bundle/recipes --verbose
```

## Common Issues

### Issue: "No recipes discovered" when running from different directory

**Symptom**: `amplihack recipe list` returns empty when running from a project other than amplihack's repo
**Cause**: The recipe is available only in a particular checkout.
**Solution**: Supply the path to the recipe or install the bundle.

### Issue: "No recipes discovered" in /tmp clone

**Symptom**: `amplihack recipe list` returns empty
**Cause**: Global recipes not installed at `~/.amplihack/.claude/recipes/`
**Solution**: Verify global installation exists

### Issue: Wrong recipe version loaded

**Symptom**: Unexpected recipe behavior
**Cause**: Multiple directories provide a recipe with that name.
**Solution**: Check the search order or supply the intended file path.

## See Also

- [Recipe Runner Documentation](./README.md)
