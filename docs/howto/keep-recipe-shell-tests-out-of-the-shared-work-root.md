---
title: Keep Recipe Shell Tests out of the Shared Work Root
type: howto
updated: 2026-11-16
related: issue #2712, issue #1808
---

# Keep Recipe Shell Tests out of the Shared Work Root

A recipe run exports `AMPLIHACK_WORK_ROOT` and `AMPLIHACK_WORK_ROOT_EXPLICIT=1`,
and every process it starts inherits them, including the pre-commit and
pre-push suites. With both set, `workflow_worktree_root.sh base` puts a new
worktree under `<work root>/worktrees/<sanitised name>-<hash8>` rather than
under `<main>/worktrees`. A recipe shell test suite that builds its fixture
repository inside its own scratch directory therefore created its worktrees
outside that scratch, and its `EXIT` trap, which removes only the scratch,
left them behind with a `.git` file pointing at nothing (#2712).

The suites now source one shared setup fragment,
`amplifier-bundle/recipes/tests/recipe-test-env.sh`, which clears the
inherited work root. Rust tests that start a suite go through the `isolated()`
command helper, which clears the whole environment. This guide covers running
a suite from inside a recipe run, adding the setup to a new suite, and the
behaviour test.

## Contents

- [Run a suite from inside a recipe run](#run-a-suite-from-inside-a-recipe-run)
- [What the shared setup clears](#what-the-shared-setup-clears)
- [Add the setup to a new suite](#add-the-setup-to-a-new-suite)
- [Which suites source it](#which-suites-source-it)
- [Start a suite from a Rust test](#start-a-suite-from-a-rust-test)
- [The behaviour test](#the-behaviour-test)
- [Troubleshooting](#troubleshooting)
- [Related](#related)

## Run a suite from inside a recipe run

Nothing extra is needed, and nothing has to be unset by hand. The same command
passes in a clean shell and inside a recipe run, and in both cases the suite's
worktrees live and die inside its own scratch directory:

```bash
bash amplifier-bundle/recipes/tests/test-default-workflow-reliability.sh
# Output ends with: PASS
```

To confirm the suite leaves the shared work root alone, compare before and
after:

```bash
WORKTREES="${AMPLIHACK_WORK_ROOT:?not inside a recipe run}/worktrees"
BEFORE="$(ls -1 "${WORKTREES}" | wc -l)"
bash amplifier-bundle/recipes/tests/test-default-workflow-reliability.sh
test "$(ls -1 "${WORKTREES}" | wc -l)" = "${BEFORE}" && echo "work root untouched"
# Output: work root untouched
```

## What the shared setup clears

`amplifier-bundle/recipes/tests/recipe-test-env.sh` is sourced, never
executed. It produces no output, creates nothing, and is safe to source twice.
Read the file rather than a copy of it; it is nine lines of code under a
comment that explains each one:

```bash
cat amplifier-bundle/recipes/tests/recipe-test-env.sh
```

It clears two names of its own, then sources
`amplifier-bundle/tools/git-repo-env.sh` and calls
`amplihack_clear_run_identity_env`, which clears the five names of
`AMPLIHACK_RUN_IDENTITY_VARS`:

| Variable | Why it is cleared |
| --- | --- |
| `AMPLIHACK_WORK_ROOT` | With `_EXPLICIT=1` it moves new worktrees to `<work root>/worktrees`, outside the suite's scratch and outside its `EXIT` trap. |
| `AMPLIHACK_WORK_ROOT_EXPLICIT` | The flag that turns the work root into the worktree base (#1808). Clearing only this one leaves a stale root for anything that reads it directly. |
| `AMPLIHACK_RUN_DIR` | A run's artefact directory holds prompts and step output. A suite writing fixtures there mixes test content into a real run's record. |
| `AMPLIHACK_RUN_ID` | Pairs with the run directory; a suite that reports it would attribute its own artefacts to the enclosing run. |
| `AMPLIHACK_RECIPE_RUN_ID` | Scopes the branch-deletion manifest under the git common directory, so a suite inheriting it writes into the outer run's record. |
| `AMPLIHACK_SESSION_TREE_DIR`, `AMPLIHACK_TREE_ID` | Name the session tree the outer run is working in. |

Only the first two names are this file's own contract. The last five are
`AMPLIHACK_RUN_IDENTITY_VARS` in `amplifier-bundle/tools/git-repo-env.sh`,
which `tests/issue_1278_git_env_isolation.sh` keeps in step with
`amplihack_git`'s Rust list; the fragment sources that file rather than
restating the names, so adding a sixth run-identity name reaches the suites
without a second edit here. `AMPLIHACK_SESSION_DEPTH` and
`AMPLIHACK_MAX_DEPTH` are deliberately absent from that list: they feed the
recursion guard. The git-repository selectors are a separate list in the same
file and are not cleared by the fragment; a suite that needs them gone calls
`amplihack_clear_git_repo_env` itself, as `test-issue-2033-qa-git-env.sh`
does.

Credential and git-identity variables such as `GH_TOKEN`, `SSH_AUTH_SOCK` and
`GIT_CONFIG_*` are not touched: dropping them changes which remote operations
a suite can perform, which is a separate decision from where worktrees land.
This is where the fragment and `isolated()` stop being halves of one contract:
`isolated()` does drop them.

Two facts about the file's placement are easy to get wrong. CI does not
discover suites by scanning the directory; `.github/workflows/ci.yml` names
each one in its own step, as `bash amplifier-bundle/recipes/tests/<suite>.sh`.
A new file in that directory is therefore never picked up, whatever it is
called, and the absent execute bit removes the remaining way it could be run
by accident. Directory-wide static guards are a different matter: the scan in
`crates/amplihack-cli/tests/issue_1570_recipe_text.rs:418-427` reads every file under
`amplifier-bundle/recipes/tests` regardless of name, so the fragment is
checked by it. Four lines of `unset` and a `.` have nothing for it to catch.

The fragment clears the variables rather than pointing the work root into the
suite's scratch, because the suites assert on the non-explicit worktree layout.
A case that needs an explicit root sets the variables itself.

## Add the setup to a new suite

Put the same five lines in every suite, immediately after the script-directory
resolution and before any step extraction, fixture build, scratch allocation or
execution:

```bash
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
TEST_ENV="${SCRIPT_DIR}/recipe-test-env.sh"
[[ -f "${TEST_ENV}" ]] || { echo "HARNESS-ERROR: missing ${TEST_ENV}" >&2; exit 2; }
# shellcheck source-path=SCRIPTDIR
# shellcheck source=recipe-test-env.sh
. "${TEST_ENV}"
```

Four details carry weight:

- **Resolve from `${BASH_SOURCE[0]}`, never from the current directory or
  `PATH`.** A `source` argument with no slash is searched along `PATH`, so the
  path must always carry a directory component and always be quoted.
- **Keep the `[[ -f ]]` guard.** Without it a rename or an incomplete install
  silently reverts the suite to the leaking behaviour. Exit 2 is the harness
  error code the suites already use.
- **Keep both shellcheck directives.** `source=` alone is resolved against the
  invoking directory, not the script's, so `shellcheck -x` from the repository
  root reports SC1091 for every suite. `source-path=SCRIPTDIR` resolves it
  against the file being checked, which is correct from any directory.
- **Keep the block byte-identical across suites.** `grep -n recipe-test-env.sh
  amplifier-bundle/recipes/tests/*.sh` then shows the guard on the adjacent
  line everywhere, which is how a missing guard is spotted.

The fragment stays repository content. Do not generate it at runtime, fetch
it, copy it through `TMPDIR` or read it from `HOME`: sourcing executes with
the suite's full privileges, so provenance is the whole control.

## Which suites source it

A suite sources the fragment if it runs `git worktree add`, directly or through
a step body it extracts. Nothing fails if a new suite omits it, so copy the
block when you add such a suite.

## Start a suite from a Rust test

A Rust test that executes a recipe shell suite starts `bash` through
`isolated()` from `tests/support/isolated_amplihack.rs`. It calls `env_clear()`
and carries over a short allowlist, so no `AMPLIHACK_WORK_ROOT*` can reach the
child even if the suite forgets to source the setup:

```rust
let output = crate::isolated_amplihack::isolated("bash")
    .arg(suite_path)
    .current_dir(&repo_root)
    .output()
    .expect("run the recipe shell suite");
assert!(output.status.success(), "suite failed:\n{}", String::from_utf8_lossy(&output.stderr));
```

`isolated()` comes first; the test's own `.env()`, `.env_remove()`,
`.current_dir()` and `.stdin()` calls follow and still win, which preserves
deliberate injections such as the `GIT_DIR` and `GIT_COMMON_DIR` values in
`issue_1671_hook_rejection_repair_test.rs`.

Two consequences to expect:

- `isolated()` sets `HOME` to a temp home shared by the test process. A suite
  that needs its own writable home sets `.env("HOME", <tempdir path>)` after
  `isolated()` — never a fixed path under `/tmp`.
- It also applies `GIT_TERMINAL_PROMPT=0`, `GIT_ASKPASS=true`,
  `SSH_ASKPASS=true` and a null stdin, and no `GH_TOKEN` survives the clear. A
  fixture that reached a real remote fails closed instead of waiting on a
  prompt. Point the fixture at a local remote; do not add a token back with a
  trailing `.env()`.

## The behaviour test

`tests/integration/issue_2712_recipe_test_work_root.rs` starts
`test-default-workflow-reliability.sh` with a work root outside the suite's
scratch and checks that the suite passes and leaves that root empty:

```bash
cargo test -p amplihack --test integration issue_2712_recipe_test_work_root::
```

## Troubleshooting

**A suite passes in a clean shell and fails inside a recipe run.** Check that
it sources the setup, and that the source runs before the first worktree is
created:

```bash
grep -n -B1 recipe-test-env.sh amplifier-bundle/recipes/tests/test-issue-840-worktree-leak-proof.sh
```

**`HARNESS-ERROR: missing .../recipe-test-env.sh`.** The fragment was not
staged. It lives in `amplifier-bundle/recipes/tests/` beside
`expected-checks-fixtures.sh` and is installed with the rest of the bundle
directory by `amplihack install`; reinstall, or confirm the file is present in
the checkout the suite resolved.

**A helper fails with `AMPLIHACK_WORK_ROOT: unbound variable` under `set -u`.**
It is reading one of the cleared names without a default. That failure is the
intended direction: it fails closed instead of acting on a stale root. Guard
the read, as `cmd_base` in `workflow_worktree_root.sh` does: its bare
`work="$AMPLIHACK_WORK_ROOT"` at line 189 is reached only through the
`${AMPLIHACK_WORK_ROOT:-}` test at line 181, which returns first when the
variable is unset. Either shape is fine as long as an unset variable cannot
reach a bare expansion.

**A worktree still appears in the shared work root.** Find which process made
it before changing anything. A branch name with a slash, such as
`feat/issue-2712-x`, puts the `.git` file one level deeper than a flat one, so
search by depth rather than by glob:

```bash
find "${AMPLIHACK_WORK_ROOT:?}/worktrees" -maxdepth 4 -name .git -exec cat {} +
# gitdir: /path/to/the/scratch/that/created/it
```

A `gitdir:` under a removed temporary directory names the suite or test that
created it. If the creator is a Rust test, route its `Command::new("bash")`
through `isolated()`; if it is a shell suite, add the source block.

**An empty `<name>-<hash8>` directory is left in the work root.** These are
leftovers from orphans already removed. They hold nothing and can be removed
with `rmdir`. Folders named `ma_in-<hash8>` (recorded in #2732) come from the
`ma$in` repository case in `tests/integration/autodrive_pr_worktree_tests.rs`:
`ma_in` is the sanitised form of that name.

## Related

- [Run recipe::run Tests Inside a Recipe Session](run-recipe-tests-inside-a-recipe-session.md) - the same leak in the `amplihack-cli` unit tests, cleared with `clear_outer_run_env()`
- [Git Repository Environment Helper](../reference/git-repo-env-helper.md) - the shell lists of `GIT_*` selectors and run-identity names that QA steps clear
- [Keep Tests from Changing PATH and HOME](keep-tests-from-changing-path-and-home.md) - giving a child process its own environment
- [Keep Tests from Prompting for Git Credentials](keep-tests-from-prompting-for-git.md) - the prompt-suppressing settings `isolated()` applies
- [Worktree Support](../worktree-support.md) - how the workflow helpers choose a worktree base
