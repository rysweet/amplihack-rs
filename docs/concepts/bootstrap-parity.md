# Bootstrap Parity

## The Bootstrap Sequence

Claude Code runs hooks as subprocesses. The executable must exist when
Claude reads the command in `settings.json`. A path into a temporary
build directory would stop working as soon as that directory was removed.

`amplihack install` deploys `amplihack-hooks` and switches the release
links before registering the installed binary's path in `settings.json`.
It verifies the assets and records the install in the manifest.
A re-stage leaves `settings.json` alone. The launch bootstrap separately
repairs missing or stale hook registrations.

## Codex bootstrap and native registration

The installer stages skills and command hooks before registering the Codex
marketplace and plugin. It records ownership and leaves hook trust to the
user. Bootstrap fills in `approval_policy = "never"` only when the setting
is absent. It preserves existing approval and sandbox preferences.

Managed recipe runners use the revision pinned in `claude-plugin/recipe-runner.rev`
and must advertise the schema-1 `codex_exec` capability.

See [Use Amplihack with Codex](../howto/install-codex-plugin.md) for the complete procedure and limitations.
