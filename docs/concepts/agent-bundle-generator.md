# Agent Bundle Generator

## What "bundle" means here

`amplihack new` reads a goal, builds an execution plan, matches skills
and packages an agent with `package_bundle` in the CLI's `new_agent`
module. The generated directory includes `main.py`, `prompt.md`,
`agent_config.json`, `README.md` and `requirements.txt`. The default
output directory is `goal_agents/`.

## Packaging support

The [Goal Agent Generator](./agent-generator.md) library offers a separate
`GoalAgentPackager::package` method. It creates the output directory if
needed and writes only `bundle.json`, a serialized `GoalAgentBundle`.
`amplihack new` does not call this packager.

## See also

- [Goal Agent Generator](./agent-generator.md)
- [Generate an Agent from a Goal](../howto/generate-agent-from-goal.md)
- [Use the Agent Bundle Generator](../howto/use-agent-bundle-generator.md)
- [Agent Generator API reference](../reference/agent-generator-api.md)
