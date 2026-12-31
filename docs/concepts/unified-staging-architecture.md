# Unified .claude/ Staging Architecture

## Why This Location

`amplihack install` stages framework files in `~/.amplihack/.claude/`.
A single user-owned directory lets tools share agents, skills and
context files without a system-wide install or a copy in each project.
Project-specific `.claude/` directories remain separate.

## Staging Process

The installer in `crates/amplihack-cli/src/commands/install/mod.rs`
stages the binaries and `amplifier-bundle` together in a release. It
checks that release before switching the links that expose it to tools.
The bundle contains recipes, modules and tools.

The installer then calls `copytree_manifest` to copy the framework
directories into `~/.amplihack/.claude/`. Those directories are separate
from the release. If copying fails after the switch, run `amplihack install`
again to finish staging them.

See [Bootstrap Parity](bootstrap-parity.md) for hook registration order
and [Self-heal asset re-stage](../features/self-heal-asset-restage.md)
for automatic repair.

## Related

- [Verify Staging](../howto/configure-hooks.md) - Check if staging worked
- [Staging API Reference](../reference/hook-specifications.md) - Developer details
- [Plugin Architecture](../concepts/framework-injection-architecture.md) - Claude Code plugin mode
