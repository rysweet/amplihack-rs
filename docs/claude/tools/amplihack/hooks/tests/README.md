# Tests for amplihack Hooks

The hook implementations and their tests live in `crates/amplihack-hooks`.
The CLI installation tests verify that staged settings invoke native hook
subcommands. Cover settings migration with isolated cases, temporary files
and end-to-end scenarios that load the resulting settings.

## Running Tests

From the repository root, run the hook tests or select the installation
check by name.

```bash
cargo test -p amplihack-hooks
cargo test -p amplihack-cli local_install_wires_settings_json_to_native_binary_subcommands
```

## Test Philosophy

All tests follow these principles:

1. **Zero-BS Implementation**: Every test works, no stubs or placeholders
2. **Fast Execution**: Unit tests complete in milliseconds
3. **Clear Assertions**: Single responsibility per test
4. **Realistic Fixtures**: Real-world scenarios
5. **TDD Pyramid**: 60% unit, 30% integration, 10% E2E

## Adding New Tests

When adding tests for new modules:

1. Follow the TDD pyramid (60/30/10)
2. Use descriptive test names
3. Create appropriate fixtures
4. Keep tests fast (<0.5s per file)
5. Document the scenarios each test covers

## Test Fixtures

Use temporary project and home directories to isolate global and project
settings. Verify that repeating installation preserves user settings and
does not register a hook twice.
