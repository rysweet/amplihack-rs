# Contributing to amplihack-rs

## Prerequisites

| Tool | Version | Purpose |
|------|---------|---------|
| Rust | 1.85+ | Core development (edition 2024) |

## Setup

```bash
git clone https://github.com/rysweet/amplihack-rs.git
cd amplihack-rs
cargo build
cargo test --workspace -- --skip fleet_probe --skip kuzu --skip fleet::fleet_local --skip memory::kuzu
```

## Pre-commit checks

Before opening a PR, run:

- **`cargo fmt --all`** — formatting check
- **`cargo clippy -- -D warnings`** — lint with zero warnings
- **`scripts/check-no-python-assets.sh`** — prevent Python implementation assets from returning
- **`scripts/check-recipes-no-python.sh`** — prevent bare Python calls in shipped recipes

## Testing

```bash
# Fast: skip LadybugDB (formerly Kuzu) C++ build and fleet probes
cargo test --workspace -- --skip fleet_probe --skip kuzu --skip fleet::fleet_local --skip memory::kuzu

# Single crate
cargo test -p amplihack-cli
cargo test -p amplihack-hooks

# Coverage
cargo llvm-cov --lib --workspace --skip fleet_probe --skip kuzu
```

## Pull request process

1. Create a feature branch from `main`
2. Ensure `cargo fmt`, `cargo clippy -- -D warnings`, and tests pass
3. Add a change-log entry file (see [Change-log entries](#change-log-entries))
4. All PRs must pass the **merge-criteria** skill before merge
5. All PRs must have a **quality-audit** cycle (3+ rounds)
6. Squash merge preferred

## Change-log entries

Each pull request adds its change-log entry as a file of its own,
`changelog.d/<issue>-<a few words>.md`, for example
`changelog.d/3700-changelog-entry-files.md`. It does not edit
`CHANGELOG.md`. Two pull requests that each add their own file change no line
in common, so one merging does not make the other conflict. The name uses
ASCII letters, digits and hyphens only, before `.md`.

The file starts with a `### <title>` heading. `#### Added`, `#### Changed` or
`#### Fixed` headings may group its points, and it links the issue it fixes.

The `release` job runs `scripts/release-changelog.sh X <date>` on the commit it
tags as `vX`. The script writes the entry files added since the previous
release tag, in file-name order, into one `## [X] - <date>` section of
`CHANGELOG.md` and removes them, in that commit only. `main` keeps the entry
files. An entry the script cannot move, such as an empty file, does not stop
the release: it stays where it is and a warning on the release run names it.
The `Test` job checks every entry file while its pull request is open (a
regular file, named as above, with text), so such an entry is caught before
it merges.

## Code standards

- All modules < 400 lines
- Test coverage ≥ 70%
- All public items documented with `///` doc comments
- No `unwrap()` in library code — use `?` or explicit error handling
- No deferred technical debt
