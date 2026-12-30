# Agent Bundle Generator

`amplihack new` runs the generator and writes an agent bundle to disk. See [Goal Agent Generator](./agent-generator.md) and [Generate an Agent from a Goal](../howto/generate-agent-from-goal.md).

## What "bundle" means here

A *bundle* is the on-disk output of `GoalAgentPackager` plus the metadata
required to publish, install, and update it as a unit:

```
my-agent/
├── manifest.json          # name, version, generator inputs
├── agent.md               # primary instructions
├── skills/                # synthesized skills
├── tools/                 # SDK tool wiring
└── tests/                 # generator-emitted smoke tests
```

The `manifest.json` shape is defined by `cli_extensions::generate_bundle`
today as a stub:

```json
{
  "name": "generated-agent",
  "version": "0.1.0",
  "prompt": "<original goal text>",
  "validated": false,
  "tested": false
}
```

## Packaging support

`GoalAgentPackager` assembles the output directory. The separate helpers in `crates/amplihack-cli/src/cli_extensions.rs` provide placeholder manifest, package and distribution operations. There is no `amplihack agent-generator bundle` command.

## See also

- [Goal Agent Generator](./agent-generator.md)
- [Generate an Agent from a Goal](../howto/generate-agent-from-goal.md)
- [Use the Agent Bundle Generator](../howto/use-agent-bundle-generator.md)
- [Agent Generator API reference](../reference/agent-generator-api.md)
