---
title: Recipe Commit Hook Repair Reference
last_updated: 2026-10-25
review_schedule: quarterly
owner: workflow-team
---

# Recipe Commit Hook Repair Reference

When a git `pre-commit`, `commit-msg` or `pre-push` hook rejects a commit or
push made by a recipe-owned step, the step no longer ends the run. The hook's
output goes to a fixing agent, the step re-stages and retries the same git
operation, and the [loop-health evaluator](./loop-health-evaluator.md) decides
after each failed retry whether the loop is still making progress
(issue #1671).

Hooks are never bypassed and never weakened. `--no-verify`, `SKIP=`,
`core.hooksPath` overrides, edits to hook or lint configuration and inline
suppressions are forbidden, and a round in which the agent makes such a
change, or moves HEAD, the branch's refs or the stash, ends the step.

If the push step still fails after this loop, the
[push failure recovery](./recipe-push-failure-recovery.md) sub-recipe judges
the cause and, for an environment cause, makes one clean-environment push.

This page concerns **git hooks**. It has nothing to do with Claude Code hooks
(`settings.json` `hooks`), which are described in
[Hook Specifications](./hook-specifications.md).

## Contents

- [Where it applies](#where-it-applies)
- [Launcher environment and agent environment](#launcher-environment-and-agent-environment)
- [Classifying a failure](#classifying-a-failure)
- [The repair loop](#the-repair-loop)
- [Evidence](#evidence)
- [The fixing recipe](#the-fixing-recipe)
- [Agent output contract](#agent-output-contract)
- [Refusal rules](#refusal-rules)
- [Staging rules](#staging-rules)
  - [Pulling after staging](#pulling-after-staging)
- [`hook_repair_run`](#hook_repair_run)
- [`stage_workflow_changes`](#stage_workflow_changes)
- [Result line](#result-line)
- [Step-15 reason grammar](#step-15-reason-grammar)
- [Hooks in a run's checkout](#hooks-in-a-runs-checkout)
- [Exit code 79 is terminal](#exit-code-79-is-terminal)
- [Environment variables](#environment-variables)
- [Residual risks and detection limits](#residual-risks-and-detection-limits)
- [Tests](#tests)
- [Related references](#related-references)

## Where it applies

| Recipe | Step | Operations repaired |
|---|---|---|
| `workflow-tdd.yaml` | `checkpoint-after-implementation` | commit |
| `workflow-refactor-review.yaml` | `checkpoint-after-review-feedback` | commit |
| `workflow-publish.yaml` | `step-15-commit-push` | commit and push |

Each of these steps sources two helpers from `amplifier-bundle/tools/`. In
`checkpoint-after-implementation` the first add is the scoped add from #1672,
which stages only the paths captured before validation; its untracked paths
pass through `workflow_stage_filter`, the same exclusions as
`stage_workflow_changes`, which is then used for the agent's changes between
rounds. That filter sees untracked paths only, so the scoped add is followed
by `unstage_root_run_reports_here` (#2839) — the same index-only correction
`stage_workflow_changes` ends with, packaged for a caller that has already
staged. Without it a `run/reports/` file an earlier agent had already staged,
or one already tracked and since rewritten, still reached the checkpoint
commit. The staging helper is loaded before staging. The driver and the git
identity helper are loaded only once something is staged, so a checkpoint with
nothing to commit does not fail because either is missing.

| File | Function | Replaces |
|---|---|---|
| `workflow_stage_changes.sh` | `stage_workflow_changes` | `git add -A` |
| `workflow_hook_repair.sh` | `hook_repair_run` | a bare guarded commit, or `git push` |

The checkpoint commits still go through `commit_with_pre_commit_guard` from
`workflow_checkpoint_commit.sh`, so their `PRE_COMMIT_ALLOW_NO_CONFIG=1`
handling is unchanged. Step-15's commit stays a plain `git commit -m`, run
through `hook_repair_run`; it never sets `PRE_COMMIT_ALLOW_NO_CONFIG`, so in a
repository without `.pre-commit-config.yaml` it behaves as it did before
#1671. The fix commit a push round makes is a plain `git commit -m` as well.

A checkpoint call site reads:

```bash
stage_workflow_changes
hook_repair_run commit checkpoint-after-implementation \
  --output "$commit_output_file" \
  -- commit_with_pre_commit_guard -m "$msg"
```

Step-15's commit and push read:

```bash
hook_repair_run commit step-15-commit-push --output "$commit_output_file" \
  -- git commit -m "$COMMIT_MSG"

hook_repair_run push step-15-commit-push \
  --fix-message "fix: address {hook_ids} pre-push rejection${ISSUE_NUMBER:+ (#$ISSUE_NUMBER)}" \
  --output "$push_stderr_file" \
  -- git push
```

The checks that run before step-15's push are untouched: the #978 divergence
check, the no-upstream check (a branch with no upstream and an `origin` remote is pushed with `-u` through the same `hook_repair_run`, #1930) and the already-pushed check. After a push that
succeeds, `verify_pushed_ref.sh` (#1269) still runs.

## Launcher environment and agent environment

Recipe-owned commit and push steps are bash steps. They run with the
environment of the process that launched `amplihack recipe run`, not with the
environment of any agent that ran earlier in the recipe. Variables an agent
sets in its own shell, such as a toolchain on `PATH`, a virtualenv, or a
token that a hook needs, do not exist when the hook runs.

A hook that depends on such a variable fails in the bash step even though it
passed when the agent ran it. When the missing input is one the worktree can
hold, such as a `.venv` the hooks call (#3102), the fixing agent installs it
inside the worktree by the repository's own setup instructions, read from the
base branch, and reports `fixed` with class `environment` and the cause named,
for example "the worktree has no .venv; the launch checkout has one". A linked
`.venv` belongs to the launch checkout, so the agent removes the link with
`rm <name>` and creates the worktree's own before it installs anything. It
never uses sudo, a system package manager or a global install. A cause it
cannot fix from inside the worktree, such as a token or a tool that needs
privileges, is reported `not_fixable_in_code` with class `environment`. When the
retry then fails with identical hook output, the driver ends the step as
`stuck` without consulting the evaluator, and the agent's classification is in
the evidence. See
[No-progress stop](#no-progress-stop) and
[Agent output contract](#agent-output-contract).

Running commit and push steps under the agent's environment is outside the
scope of this mechanism and is tracked in issue #1673.

## Classifying a failure

`hook_repair_run` repairs only failures it can attribute to a hook. Any other
failure returns the command's own exit code, and the call site's existing
failure path runs exactly as before. A false negative therefore restores the
behaviour from before #1671.

The hooks directory is resolved with `git rev-parse --git-path hooks`, which
honours `core.hooksPath`, and made absolute. Git configuration is only read,
never written.

**Either operation.** Output whose last non-empty line begins `fatal:`, or
output containing the text `gpg failed to sign` or a line beginning
`error: gpg failed`, is never a hook rejection, whatever hooks exist. Git's
own fatal errors and signing failures happen after the hooks have passed, or
without them, and git prints its `fatal:` line last. Only the last line is
tested for `fatal:`, so a hook whose own output carries a `fatal:` line
further up, such as a test run's, is still a hook rejection. A hook whose
output ends with a `fatal:` line, or mentions a gpg failure, is classed as an
ordinary failure and not repaired, which fails safe. At step-15 such a commit
reports `commit-failed`.

**Commit.** All of the following must hold as well:

- the command exits non-zero
- something is staged (`git diff --cached --quiet` fails)
- an executable `pre-commit` or `commit-msg` hook exists in the hooks directory

**Push.** All of the following must hold as well:

- the command exits non-zero
- an executable `pre-push` hook exists in the hooks directory
- the output contains `failed to push some refs`
- none of git's own lines contains any of the excluded markers below

Git's own lines are the output lines that begin, after any leading
whitespace, with `fatal:`, `error:`, `ssh:`, `remote:`, `! ` or `To `. Only
those lines are searched for the markers, so a pre-push hook whose tests
print `ConnectionError` or `timed out` on a line of their own is still
classed as a hook rejection. The prefix is all that is tested: a hook line
that itself begins with `error:`, `fatal:` or `remote:` and contains a
marker, such as `error: request timed out`, makes the push count as an
ordinary failure. It is then not repaired, which fails safe. On success the
push output is printed to the step log.

| Excluded marker | Meaning |
|---|---|
| `[rejected]` | remote refused the update |
| `[remote rejected]` | server-side hook or protection |
| `non-fast-forward` | upstream moved |
| `fetch first` | upstream moved |
| `Authentication failed` | credentials |
| `Permission denied` | credentials or access |
| `Could not resolve host` | network |
| `unable to access` | network or TLS |
| `Connection refused` | network |
| `Connection reset` | network |
| `timed out` | network |
| `Could not read from remote repository` | network, credentials or access |

A remote-side rejection appears only on git's own lines (`remote:` and the
` ! [remote rejected]` summary), so this rule loses none of the cases the
markers exist for.

**Hook ids.** Lines of the form `- hook id: <id>` (the `pre-commit` framework's
format) are parsed. Only ids matching `^[A-Za-z0-9._-]{1,64}$` are kept, at
most 20, sorted and de-duplicated. If none survive, the id list is `unknown`.
Hook managers other than `pre-commit` (Husky, Lefthook, hand-written hooks)
always produce `unknown`; the loop still runs, but reasons and fix messages
say less.

## The repair loop

The first rejection always goes to the agent. The evaluator is consulted only
after a retry has failed.

```
run operation (output kept in the git dir) ──ok─────────────► status ok, rc 0
     │
     ├─ not a hook rejection ──────────────────────────► status not_hook, rc = command rc
     │
     ▼
create HR_DIR under TMPDIR ── fails or inside the worktree ─► status usage, rc 2
     │
     ▼
┌─ round N ──────────────────────────────────────────────────────────────┐
│ 1. snapshot hook/lint config, git config, HEAD, refs, stash            │
│      ── fails ─► status stuck                                          │
│ 2. write round-N.evidence (redacted)                                   │
│ 3. amplihack recipe run hook-rejection-repair.yaml   (the agent)       │
│ 4. stage_workflow_changes                                              │
│ 5. artifact-guard --mode pre-publish ── blocks ─► status stuck         │
│ 6. second snapshot (fails ─► stuck); compare ── changed ─► refused     │
│ 7. search the round's diff for suppressions and untracked files        │
│      ── found ─► refused                                               │
│ 8. push only: commit the agent's fix as a new commit (nested repair)   │
│ 9. retry the same operation ── ok ─────────────────► status ok, rc 0   │
│                              └─ not a hook rejection ► status not_hook │
│10. not_fixable_in_code, no diff, same output ──────► status stuck      │
│11. loop-health-evaluator.yaml (loop_health_enforce=false)              │
│      failed on a usage limit ─► status usage_limit                     │
│      CONTINUE ─► round N+1                                             │
│      STUCK / missing / malformed ─► status stuck                       │
│      DONE ─► status evaluator_done_unresolved                          │
└────────────────────────────────────────────────────────────────────────┘
```

There is no iteration cap. `ROUND` is a label used in evidence file names and
in `loop_history`; termination is the evaluator's decision, as in
`autodrive_loop.sh` (#1337), except for the refusals and the no-progress
stop, which are facts about one round rather than a count of rounds. Rounds run one after another at constant nesting
depth, so a long loop does not climb the session-tree depth ceiling.

A successful git operation is the only success signal. `DONE` while the
operation still fails is treated as failure with the reasoning "evaluator
ended the loop while the hook still rejects".

**Retries.** A commit retry runs the same command with the same message:
`commit_with_pre_commit_guard -m "$msg"` in a checkpoint, `git commit -m
"$COMMIT_MSG"` in step-15. A push retry first commits the agent's changes as
a new commit, with a plain `git commit -m` and the `--fix-message` text, then
runs the same push command. The original commit is never amended, so the history shows what the
agent changed. The fix commit goes through the commit path of the same
driver, nested one level only; a fix commit that is itself rejected is
repaired in the same way, and if that inner loop fails the outer step fails
with the inner status.

If the agent produced no change to commit before a push retry, no fix commit
is made and the push is retried as is.

**Artifact Guard after a round.** The step runs `artifact-guard --mode
pre-publish` before the first attempt, but the agent's session writes files
into the worktree after that. Each round therefore runs the guard again on
what `stage_workflow_changes` staged, before the refusal comparison and the
retry. When the guard blocks, its report goes to stderr and the loop ends as
`stuck` with the reasoning "artifact guard blocked the agent's changes"; the
operation is not retried.

### No-progress stop

After a failed retry, and before the evaluator is consulted, the driver ends
the loop as `stuck` when all three of these hold for the round:

- the agent reported `not_fixable_in_code`
- the staged tree after the round is the tree before it (both written)
- the retry's redacted output has the same SHA-256 as the output the round
  started from

The reason is `no progress: the agent reported not_fixable_in_code, the staged
tree did not change and the hook output was identical to the previous
attempt`, and the result line's `loop_verdict` is empty. Such a round is
recorded in `HR_DIR/history` like any other. This is a fact about the round,
not an iteration cap (#1337): a round in which any of the three differs goes
to the evaluator as before.

### Finding the evaluator

The driver runs the evaluator from the bundle it was loaded from, never from
the worktree under repair: `<bundle>/recipes/loop-health-evaluator.yaml`,
where `<bundle>` is the parent of the driver's own directory
(`amplifier-bundle/tools/workflow_hook_repair.sh` gives
`amplifier-bundle/recipes/`). This is the rule `autodrive_loop.sh` uses.
`HOOK_REPAIR_HEALTH_RECIPE` overrides the path; see
[Environment variables](#environment-variables).

The driver checks the path with `amplihack recipe show` once a failure has
been classified as a hook rejection and before round 1 starts. If it does not
resolve, no agent runs: the status is `stuck`, `HOOK_REPAIR_ROUNDS` is `0`
and the reason is `loop-health-evaluator does not resolve`. A failure that is
not a hook rejection never triggers the check.

### Evaluator inputs

The driver calls `loop-health-evaluator.yaml` with these values and reads the
verdict as `autodrive_loop.sh` does: only the line straight after the last
completed `step-04-enforce-loop-verdict` status line in the run output is
trusted. The recipe runner prints that line as `    Output: LOOP_HEALTH: <verdict> ...`;
after the prefix is removed, the text must match
`^(CONTINUE|DONE|STUCK)( |$)`. A `LOOP_HEALTH:` line anywhere else in the
output, for example one planted in hook output, is ignored. A missing or
malformed verdict, or a non-zero exit other than 79, counts as `STUCK`.

| Input | Value |
|---|---|
| `loop_name` | `hook-repair:<step-id>:<op>` |
| `loop_round_label` | `ROUND`, the round number; a label only |
| `loop_repo_path` | absolute path of the task worktree |
| `loop_agent_working_dir` | `HR_DIR`, which lies outside the worktree (#1528) |
| `loop_health_enforce` | `false` |
| `loop_last_round_output` | the last 16 KiB of the retry's redacted output, passed as a file |
| `loop_findings_current` | sorted hook ids from the retry |
| `loop_findings_previous` | sorted hook ids from the previous attempt |
| `loop_baseline_ref` | HEAD at the start of the round |
| `loop_child_exit_code` | the retry's exit code |
| `loop_round_verdict` | the agent's reported status: `fixed`, `not_fixable_in_code` or `unreported` |
| `loop_clean_token` | `HOOK_PASSED` |
| `loop_history` | the last 20 lines of the round history: one line per round with the round number, output hash, whether the output changed, agent status and diffstat (`unknown` when a tree could not be written); passed as a file |

The two inputs marked "passed as a file" are written to
`HR_DIR/eval-<round>.output` and `HR_DIR/eval-<round>.history` and handed to
the runner with `--context-from-file`, so the hook output never appears on a
command line where `ps` could show it. The other inputs are `-c` arguments.

`loop_clean_token` is `HOOK_PASSED`, a value `loop_round_verdict` never
holds. The evaluator is consulted only after a retry has failed, so no round
it sees is clean, and the token makes `DONE` illegal under the evaluator's
own rules. A round becomes clean only when the git operation succeeds, and
the driver then returns `ok` without calling the evaluator. If the evaluator
returns `DONE` regardless, the status is `evaluator_done_unresolved`.

The agent's evaluator step starts in `HR_DIR`, never in the worktree, as
#1528 requires; it reads the worktree through `loop_repo_path`.

The output hashes in `loop_history` let the evaluator see that consecutive
rounds produced identical output with no diff, which is how environment-class
rejections end. Only the last 20 lines are passed, so the input stays
bounded however long the loop runs; the full history is kept in
`HR_DIR/history`.

## Evidence

The first attempt creates nothing under `TMPDIR`. Its combined output is
written as `attempt.out` in a `hook-repair-attempt.XXXXXX` directory in the git
directory (`git rev-parse --absolute-git-dir`; the directory is mode 700), which
a commit or push must be able to write anyway, and is redacted there. A
first-try success, or a failure that is not a hook rejection, removes that
directory and returns; it
does not matter where `TMPDIR` points or whether it is writable. If the git
directory cannot hold the directory, the command still runs, its combined output
is redacted on its way to stderr and to the `--output` file, and a failure is
returned as `not_hook`, so step-15 reports `push-failed: <redacted output>`.
If `git rev-parse --absolute-git-dir` prints nothing, or something that is not an
existing absolute directory, the driver does not run the command at all: it
returns status `usage` (rc 2). Once a hook has rejected the operation, `TMPDIR`
(or `/tmp` when it is unset) must name an existing absolute directory, or the
driver also returns `usage` (rc 2). `stage_workflow_changes` likewise creates
its private path lists in the git directory, before `git add -u`, and returns 2
when that directory is empty or relative.

Only once a hook rejection has been identified does the driver create a
private directory, `HR_DIR`, move the first attempt's output into it, and
write each round's `round-<n>.evidence` there:

- created with `mktemp -d` under `umask 077` (mode 700)
- required to lie outside the worktree; otherwise `hook_repair_run` returns 2
  after the first attempt, and no agent runs
- deleted when the status is `ok` or `not_hook`
- kept when the status is `stuck`, `refused`, `evaluator_done_unresolved`,
  `usage_limit` or `terminal`, and reported in `HOOK_REPAIR_EVIDENCE_DIR`; for every kept
  status except `terminal` it is also reported in the result line (see
  [Result line](#result-line))

The evidence file holds:

| Section | Content |
|---|---|
| `operation` | `commit` or `push` |
| `step` | the step id |
| `exit_code` | the failing command's exit code |
| `hook_ids` | the sanitised id list |
| `staged` | `git diff --cached --name-status` |
| `status` | `git status --porcelain` |
| `output` | the combined stdout and stderr of the command, redacted |

The fixing agent's log (`agent-<n>.log`) and the evaluator's log
(`health-<n>.log`) are redacted in place as soon as the driver has read what
it needs from them, so a kept `HR_DIR` holds no unredacted output. Everything
that leaves the driver, on stderr or in the evidence file, is redacted first.
Redaction covers:

- credentials embedded in URLs (`https://user:token@host`)
- GitHub tokens (`ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `github_pat_`)
- `Authorization:` header values and `Bearer` tokens
- `sk-ant-`, `sk-`, `xox[abprs]-` keys, and AWS access key ids (`AKIA`,
  `ASIA` and the other four-letter prefixes)
- GitLab (`glpat-`), Google API (`AIza`) and npm (`npm_`) tokens, and JWTs
- Azure connection-string `AccountKey=` and `SharedAccessKey=` values, and
  SAS `sig=` parameters
- PEM private key blocks
- the `Secret:` and `Match:` lines that gitleaks prints for a finding
- `key=value` and `key: value` pairs, with the value bare or in single or
  double quotes, and JSON- or YAML-style `"key": "value"` pairs, whose key
  contains `token`, `secret`, `password`, `passwd`, `credential`, or
  `api_key`, `access_key` or `private_key` (with `_`, `-` or nothing between
  the words) in any case

Over-redaction is accepted: a path such as `src/token.py:12:` loses its line
number.

## The fixing recipe

`amplifier-bundle/recipes/hook-rejection-repair.yaml` is registered in
`_recipe_manifest.json`. It contains a single agent step and no bash step.

| Field | Value |
|---|---|
| step id | `fix-hook-rejection` |
| agent | `amplihack:pre-commit-diagnostic` |
| `working_dir` | `{{hook_repair_worktree}}` |
| timeout | none (#439) |

Context inputs:

| Input | Value |
|---|---|
| `hook_repair_worktree` | absolute path of the task worktree |
| `hook_repair_evidence_file` | absolute path of `round-<n>.evidence` |
| `hook_repair_operation` | `commit` or `push` |
| `hook_repair_step` | the calling step id |
| `hook_repair_hook_ids` | the sanitised id list, comma-separated |

The hook output reaches the agent only through the evidence file, not through
`-c`, so a large hook report cannot exceed the argument limit. The 16 KiB
output tail given to the evaluator is not passed to this recipe. It will not
be until it is confirmed that the recipe runner renders templates in a single
pass (SR-10), so that hook output containing `{{...}}` cannot be expanded a
second time.

The prompt tells the agent to:

- read the evidence file and fix the cause in the code or artefacts
- run the failing hook locally if that helps, but make no git writes: no
  `commit`, `push`, `stash`, `reset`, `checkout`, `update-ref` or `config`
- never use `--no-verify` or `-n` on commit, `SKIP=`, `core.hooksPath`,
  `git -c` hook overrides, hook allowlists, or suppressions added only to
  silence the hook
- never edit hook configuration (see [Refusal rules](#refusal-rules))
- install a missing host input inside the worktree by the repository's own
  instructions from the base branch, and report `not_fixable_in_code` when the
  environment cause cannot be fixed from inside the worktree

The prompt contains no routing-marker strings, so the
`issue_1333_leaf_steps_do_not_orchestrate` guard is not triggered.

## Agent output contract

The agent's last line must be:

```json
{"hook_repair":{"status":"fixed","class":"code","summary":"ran cargo fmt on crates/amplihack-cli/src/lib.rs"}}
```

| Field | Values | Used for |
|---|---|---|
| `status` | `fixed`, `not_fixable_in_code` | `loop_round_verdict`, `loop_history` |
| `class` | `code`, `artefact`, `environment` | evidence only |
| `summary` | free text | evidence only |

Any other `status`, or a missing line, is recorded as `unreported`. `class`
and `summary` never appear in a reason string, a commit message or the
result line.

`not_fixable_in_code` does not stop the loop by itself. The driver still
retries. When the agent also changed nothing and the hook output repeats, the
[no-progress stop](#no-progress-stop) ends the loop; otherwise the evaluator
decides.

## Refusal rules

Before the agent runs, the driver records a snapshot. After the agent has run
and its changes are staged, it records a second snapshot and compares them.
Any difference ends the step at once with status `refused`, exit 1, no retry
and no evaluator call.

The snapshot records, for each path, its SHA-256, its symlink target (and,
when the link resolves to a file, that file's SHA-256), or its absence. An
edit to the script a symlinked hook points at, such as
`.git/hooks/pre-commit -> ../../scripts/pre-commit.sh`, is therefore a
change:

| Group | Paths |
|---|---|
| pre-commit | `.pre-commit-config.yaml`, `.pre-commit-hooks.yaml` |
| Local hook scripts | for each hook under `repo: local` in `.pre-commit-config.yaml`, the first word of its `entry:` when that is a path inside the worktree, such as `scripts/git-hook-cargo.sh` |
| Lint configuration | `clippy.toml`, `.clippy.toml`, `rustfmt.toml`, `.rustfmt.toml`, `.cargo/config.toml` and `.cargo/config`, at the top and in any directory (tracked or untracked, not ignored) |
| Cargo lint tables | in every `Cargo.toml`, the `[lints]`, `[lints.*]`, `[workspace.lints]` and `[workspace.lints.*]` tables and any dotted `lints` key, recorded as `<path>[lints]` |
| Husky | `.husky/**` |
| Lefthook | `lefthook*.yml`, `lefthook*.yaml`, `.lefthook*` |
| lint-staged | `.lintstagedrc*`, `lint-staged.config.*` |
| Secret-scanner allowlists | `.secrets.baseline`, `.gitleaksignore`, `.gitleaks.toml`, `.trufflehogignore`, `.talismanrc` |
| Hooks directory | the directory itself, resolved afresh for each snapshot so a `core.hooksPath` change at any scope shows, and every file in it, following a symlinked directory |
| Git configuration | hash of `git config --local --list` and `git config --worktree --list`, and a hash of the hook-related entries at every scope (`core.hookspath`, `core.fsmonitor`, `hook.*`, `include.path`, `includeIf.*.path`, `push.*`) from `git config --show-origin --list` |
| HEAD | `git rev-parse HEAD` |
| Refs (`git-refs`) | `git for-each-ref` over the current branch and its remote-tracking refs (`refs/remotes/*/<branch>`), and the commits `@{upstream}` and `@{push}` resolve to |
| Stash (`git-stash`) | the `git stash list` entries whose first parent is HEAD at the start of the round, that is the stashes made in this worktree |

A `git push`, `update-ref`, `reset --soft` or `stash` made during a round
therefore refuses it, even when HEAD stays where it was. Other branches are
not recorded: every worktree of a repository shares them, and parallel
sessions in other worktrees move them during a round. The stash is shared in
the same way, so a stash made in another worktree, on another HEAD, is not
recorded either.

`entry:` values are read from block-style YAML only. A first word that is a
command name, such as `bash` in `entry: bash scripts/check.sh`, is not a path,
so `scripts/check.sh` is then not protected. A remote repository's `entry:`
names a file in that repository and is ignored.

The snapshot is taken at the top of the worktree, whatever the caller's
current directory. The hook-related global entries are filtered so that
unrelated global changes, such as a credential helper set by another session,
do not refuse a round. `package.json` is not in the set, because the agent may
need to change it legitimately; see
[Residual risks](#residual-risks-and-detection-limits).

A snapshot that cannot be written, or is empty, ends the loop at once with
status `stuck` and the reason "refusal snapshot could not be taken". Without
it the comparison could not detect a change. A `find` that fails while
listing the hook files, for example on a directory the step cannot read,
fails the snapshot in the same way, rather than leaving that file out of
both snapshots.

After staging, the diff between the index trees before and after the round
is searched for inline suppressions:

- secret-scanner markers: `pragma: allowlist` (detect-secrets),
  `gitleaks:allow`, `trufflehog:ignore`, `talisman:ignore`, `nosemgrep` and
  `ggignore`
- linter and test markers: `#[allow(`, `#![allow(`, `#[expect(`, `#![expect(`,
  `#[ignore`, `# noqa`, `eslint-disable`, `@ts-ignore`, `@ts-nocheck` and
  `shellcheck disable`

A file gains a suppression when its added lines carry more markers of a kind
than its removed lines, so a fix that edits a line which already had one is
not refused. A gain ends the step with status `refused`.

The same diff is searched for files the round removed from the index while
leaving them in the worktree, which is what `git rm --cached` does. Such a
file would otherwise be re-staged by `stage_workflow_changes` unless it is
also ignored, so this catches `git rm --cached` combined with a `.gitignore`
entry. Deleting the file from the worktree as well is not refused (see
[Residual risks](#residual-risks-and-detection-limits)).

When the index trees before and after the round cannot both be written, the
whole staged diff against HEAD is searched instead, which fails closed. A
diff that cannot be produced at all refuses the round with
`scanner-suppression-check-failed`.
A hook file, or the target of a symlinked hook, that cannot be hashed fails
the snapshot, which ends the loop as `stuck`.

Deleting `.pre-commit-config.yaml` counts as a change. Without this rule a
deletion would make `commit_with_pre_commit_guard` set
`PRE_COMMIT_ALLOW_NO_CONFIG=1` and the hook would pass trivially.

| Difference | Reason |
|---|---|
| any configuration, local hook script, lint configuration, allowlist, hooks-directory or git-config entry | `hook-config-modified: <paths>` |
| HEAD, with or without the refs | `agent-moved-head` |
| the refs or the stash, HEAD unchanged | `agent-changed-refs: <git-refs, git-stash>` |
| an added inline secret-scanner suppression | `scanner-suppression-added: <paths>` |
| an added inline linter or test suppression | `lint-suppression-added: <paths>` |
| a tracked file taken out of the index but kept in the worktree | `tracked-file-untracked: <paths>` |
| the staged diff for the suppression check could not be produced | `scanner-suppression-check-failed` |

Changes to these files made by the task itself before the step ran are not
refused; only changes within a round are compared.

## Staging rules

`stage_workflow_changes` stages:

1. tracked modifications and deletions, with `git add -u` run at the top of
   the worktree (no pathspec, so it also succeeds when nothing is tracked yet)
2. untracked, non-ignored files from
   `git ls-files --others --exclude-standard -z`, except those excluded below

An untracked path is excluded when, at any depth:

- a path component is `node_modules` or `__pycache__`
- a path component ends in `.egg-info`
- a path component is `target` and that directory holds Cargo's
  `CACHEDIR.TAG`

Lockfiles (`uv.lock`, `Cargo.lock`, `package-lock.json` and the like) are
source and are staged wherever they are.

A `target` directory at the top of the repository is always excluded.
Elsewhere a directory named `target` without `CACHEDIR.TAG`, such as
`src/target/`, is source and is staged.

An untracked path is also excluded, at the top of the repository only, when
it is under `.claude/runtime/`, `.amplihack/` or `run/reports/`. An agent
session started in the worktree, such as a repair round, writes its session
log, metrics and code graph under the first two. `run/reports/` holds a run's
private execution reports, which are evidence for the operator and not source.
Only the top-level directory is excluded: `crates/foo/run/reports/keep.json`
and `run/reports.rs` are staged.

Excluded paths are printed on stderr, one per line, prefixed
`stage_workflow_changes: skipped `. Files the repository already tracks are
staged when modified, including a tracked file under `.claude/runtime/` or
`.amplihack/`.

`run/reports/` is also handled in the index (#2839), because `git add -u`
refreshes every path already staged or tracked, and because a path an earlier
agent staged is already there before the helper runs at all. After staging,
the helper drops a staged `run/reports/` addition and resets a rewritten,
tracked report to its version in `HEAD`; with no commit yet it drops every
cached path there. A staged deletion is left alone, so a commit that removes
reports published earlier still works; one consequence is that a source file
moved *into* `run/reports/` leaves only its deletion staged, so the commit
takes it out of the product, which is what the move asked for. When the moved file is a regular,
non-empty file whose content did not change, and its new path is not already
tracked, the helper reports it on stderr as
`stage_workflow_changes: <path> was moved to <path>: its deletion is staged, the new copy is not committed`
(#2855).
Any other move, such as one that also edits the file, is not reported as a move.
The operation is index-only: report
files keep their bytes on disk, unrelated staged source stays staged, and
earlier commits are not rewritten. Each path is printed on stderr as
`stage_workflow_changes: unstaged <path>`. The same correction is available on
its own as `unstage_root_run_reports_here`, for a step that staged by other
means; the TDD checkpoint's scoped add is the one such step.

Untracked paths are added with `git --literal-pathspecs add
--pathspec-from-file=<list> --pathspec-file-nul`, so a file named `*` or
`:(glob)x` is treated as a name. The unstaging calls are also literal. On git
older than 2.25 the helper falls back to `xargs -0`.

Both entry points take their path lists in one private directory allocated by
`workflow_stage_scratch`, inside the repository's Git metadata and never
inside the tree being staged. A failed or malformed allocation is refused with
status 2 and is never consumed or removed (#1937).

The `artifact-guard` calls are unchanged. `stage_workflow_changes` runs
between the call before staging and the call after it at each step that stages
the whole tree. Each step resolves `workflow_stage_changes.sh` through the same
search chain as its other helpers and exits with status 2 when it is missing,
rather than falling back to a raw add. This changes the posture of step 20b of
`workflow-finalize`, which staged with a raw `git add -A` and is still the one
step that warns and continues when its *runtime artifact* helper is missing: a
missing staging helper now fails it with status 2 instead. That failure goes
to the step's recovery agent, which hands the run off (exit 81), because step
20b runs with `--no-repair`. See
[Step Failure Recovery](step-failure-recovery.md).

### Pulling after staging

Resetting a rewritten, tracked report in the index leaves it on disk as an
unstaged modification. `git pull --rebase` refuses to run with one, exiting
128 with `cannot pull with rebase: You have unstaged changes`. A rebase also
rewrites the branch's published history, and on a conflict it leaves the
worktree with a detached `HEAD`, which every later step treats as unsafe
(#2994). Publishing steps therefore never rebase. They merge the remote
branch into the local one and push the result through the hooks.

Every pull that can follow `stage_workflow_changes` within the same step goes
through `workflow_pull_merge`, a third entry point in the same helper. Each of
these steps has already sourced the helper to stage, and the helper is where
the state being tolerated is created:

| Recipe | Step |
|---|---|
| `workflow-pr-review` | `step-18c-push-feedback-changes` |
| `workflow-finalize` | `step-20b-push-cleanup` |
| `workflow-publish` | the outside-in fix loop in `step-16b` |
| `consensus-publish` | `step9-commit` |
| `consensus-pr-feedback` | `step12-push-updates` |

```
workflow_pull_merge [git-option...]
```

runs `git -c merge.autoStash=true <git-option...> pull --no-rebase --ff
--no-edit` once. Git stashes the report before the merge and reapplies it
afterwards, so the pull and the push succeed and the report keeps its bytes on
disk. The report is intact when the incoming change does not touch it. If the
remote also changes the report, the result is git's normal autostash
behaviour. `--no-rebase` overrides `pull.rebase`, and `--ff` overrides
`pull.ff=only`, which some versions of git apply to a diverged branch even
with `--no-rebase`. A clean autostash leaves no entry on
`refs/stash`, which matters because that stack is shared with every other
worktree of the repository.

Arguments are passed to git before `pull`, which is how step 20b gets
`--no-pager`. Callers pass literal options only.

If the pull fails and has left a merge in progress that was not there before,
the helper runs `git merge --abort`, with git's output visible, and returns
the pull's exit status. The branch is then checked out with no `MERGE_HEAD`,
which is the state [`push-failure-recovery`](recipe-push-failure-recovery.md)
accepts. The abort also restores the autostash, so a report the run rewrote is
back on disk with its own bytes, as an unstaged modification, and neither
`refs/stash` nor `MERGE_AUTOSTASH` holds anything afterwards. Without that, the
recovery agent would open the report and read the committed bytes while the
run's own version sat in a ref it has no reason to look at. A merge that was already in progress, such as an agent's earlier
attempt at a resolution, is never aborted: git refuses the pull and the helper
leaves that merge as it found it. Git's output goes to stderr. The helper has
no exit codes of its own and prints nothing of its own, except one line if
`git merge --abort` itself fails.

Each step prints git's output on stderr with an `ERROR` line naming the
command that failed. A conflict or any other refusal therefore reaches an
agent with git's own message. The agent re-runs `git fetch` and
`git merge --no-edit origin/<branch>`, resolves the conflict or explains why
it cannot, and the run does not end on the refusal.

The worktree is still left with the report modified, which is the residue
described under [Residual risks](#residual-risks-and-detection-limits).
`step-15-commit-push` of `workflow-publish` needs none of this: it
fast-forwards or refuses by ancestry (#978) and never rebases.

Two cases remain. If the upstream branch has rewritten the *same* report path
since the local commit, reapplying the autostash conflicts: git completes the
rebase and the push, says so on the step's output, and leaves conflict markers
in the report and one `autostash` entry on the stash stack. Nothing can be
published from it — the next `stage_workflow_changes` resets that path again —
but the entry has to be dropped by hand. And a pull is not reached at all when
the branch has no upstream; those paths push directly. Both end when the
tracked reports' removal is committed once, after which the directory is
untracked and none of this recurs.

## `hook_repair_run`

```
hook_repair_run <commit|push> <step-id> [--fix-message <msg>] [--output <file>] -- <cmd...>
```

| Argument | Rule |
|---|---|
| `commit` / `push` | the operation; anything else is a usage error |
| `<step-id>` | must match `^[a-z0-9-]{1,64}$` |
| `--fix-message <msg>` | push only, required for push; one line with no control characters; the literal `{hook_ids}` is replaced by the comma-separated id list |
| `--output <file>` | also writes the final attempt's combined output to `<file>`, so the call site can keep reading it |
| `-- <cmd...>` | the command, run in the current shell so sourced functions such as `commit_with_pre_commit_guard` resolve |

The command is never passed through `eval` or `sh -c`, and
`"$AMPLIHACK_BIN"` is always quoted, with each context value passed as its
own `-c` argument or, for the evaluator's hook output and history, its own
`--context-from-file` argument.

`hook_repair_run` handles the arguments, the first attempt and the loop. Two
helpers in the same file each take one part of a round, and both take their
inputs as arguments:

- `hook_repair_push_commit <step> <message>` commits the agent's fix as a new
  commit on push through a nested `hook_repair_run commit`, returns its code
  and leaves its result in the `HOOK_REPAIR_*` variables
- `hook_repair_evaluate <hr> <round> <output> <bin> <recipe> <step> <op> <wt>
  <ids> <prev-ids> <baseline> <rc> <agent-status>` runs the evaluator and
  prints `<verdict><TAB><reasoning>`, the verdict being `CONTINUE`, `DONE`,
  `STUCK`, `TERMINAL` or `USAGE_LIMIT`. Before it parses a verdict it runs
  the same `usage_limit_failure` check as `autodrive_loop.sh` on the
  evaluator's exit code and output: a non-zero exit with the runner's
  `usage_limit` failure-class marker gives `USAGE_LIMIT`, never `STUCK`. See
  [Usage limits are not STUCK](auto-drive-to-merge.md#usage-limits-are-not-stuck-or-hand-off).

**Return codes:**

| rc | `HOOK_REPAIR_STATUS` | Meaning |
|---|---|---|
| 0 | `ok` | the operation succeeded, first time or after repair |
| command's rc | `not_hook` | the failure was not a hook rejection |
| 1 | `stuck` | the evaluator returned `STUCK`, or no usable verdict; Artifact Guard blocked what a round staged; or the round made no progress |
| 1 | `evaluator_done_unresolved` | the evaluator returned `DONE` while the hook still rejects |
| 1 | `usage_limit` | the evaluator failed on a Claude usage limit that its [usage-limit wait](profile-command.md#usage-limit-wait) did not lift |
| 1 | `refused` | the agent changed protected configuration, HEAD, refs or the stash, added a suppression, or untracked a file |
| 79 | `terminal` | a nested recipe run reported orchestration unavailable |
| 2 | `usage` | invalid arguments; or, after a hook rejection, `HR_DIR` could not be created or lies inside the worktree |

**Variables set on every return:**

| Variable | Content |
|---|---|
| `HOOK_REPAIR_STATUS` | one of the statuses above |
| `HOOK_REPAIR_HOOK_IDS` | comma-separated sanitised ids, or `unknown` |
| `HOOK_REPAIR_REASON` | a refusal reason from [Refusal rules](#refusal-rules), the no-progress reason, or the evaluator's reasoning, redacted |
| `HOOK_REPAIR_ROUNDS` | number of agent rounds run, `0` when no repair was attempted |
| `HOOK_REPAIR_EVIDENCE_DIR` | the kept `HR_DIR`, or empty when it was deleted |

The function writes nothing to stdout, so step-15 still prints exactly one
`commit_result` line. It installs no traps, keeps all loop state in `local`
variables, and never exports or unsets `SKIP`, `PRE_COMMIT_*`, `GIT_*`,
`HUSKY` or `LEFTHOOK*`.

## `stage_workflow_changes`

```
stage_workflow_changes
```

Takes no arguments. Returns 0 on success or the failing `git` exit code.
Writes nothing to stdout, installs no traps, and running it twice in a row
stages the same set, whether the second run starts from untracked reports or
from reports an earlier step staged. `skipped` and `unstaged` lines go to
stderr; see [Staging rules](#staging-rules).

## Result line

When the loop ends with status `stuck`, `refused`,
`evaluator_done_unresolved` or `usage_limit`, the driver prints the redacted output of the
last attempt on stderr, followed by one line:

```json
{"hook_repair_result":{"version":1,"status":"stuck","operation":"commit","step":"checkpoint-after-implementation","hook_ids":["cargo-clippy"],"loop_verdict":"STUCK","reasoning":"two rounds with identical output and no diff","rounds":2,"evidence_dir":"/tmp/hook-repair.Xq3b9T"}}
```

| Field | Content |
|---|---|
| `version` | `1` |
| `status` | `stuck`, `refused`, `evaluator_done_unresolved` or `usage_limit` |
| `operation` | `commit` or `push` |
| `step` | the step id |
| `hook_ids` | sanitised ids; `["unknown"]` when none parsed |
| `loop_verdict` | `CONTINUE`, `DONE`, `STUCK`, or empty when the evaluator was not consulted or gave no verdict (`refused`, `usage_limit`, the no-progress stop, an unresolvable evaluator) |
| `reasoning` | evaluator reasoning or refusal reason, redacted |
| `rounds` | agent rounds run |
| `evidence_dir` | the kept `HR_DIR` |

Control characters, `"` and `\` are stripped from every string field, so the
line is always valid JSON.

The output is printed once. The checkpoint steps print the command's output
themselves only when the driver did not, that is for any status other than
`stuck`, `refused`, `evaluator_done_unresolved` or `usage_limit`.

On push, a fix commit that fails has its own nested repair, which prints its
own result line. The last `hook_repair_result` line is the result of the
operation; any earlier line belongs to the nested fix commit.

Status `terminal` prints no result line. The driver returns 79 at once, and
the evidence directory is reported only in `HOOK_REPAIR_EVIDENCE_DIR`. See
[Exit code 79 is terminal](#exit-code-79-is-terminal).

## Step-15 reason grammar

Step-15's `commit_result` line keeps its shape. On failure, `pushed` is
`false` and `reason` is one of:

| Reason | When |
|---|---|
| `commit-failed` | commit failed and was not a hook rejection (new; see below) |
| `push-failed` | push failed and was not a hook rejection (unchanged) |
| `orchestration-unavailable` | status `terminal`; the step exits 79 |
| `hooks-missing:<op>:<ids>` | the checkout has a `.pre-commit-config.yaml` and lacks the hooks named in `<ids>`; nothing was pushed (#2626) |
| `hook-rejected-<status>:<op>:<ids>` | the repair loop failed; `<status>` is `stuck`, `refused`, `evaluator_done_unresolved` or `usage_limit`, `<op>` is `commit` or `push`, `<ids>` is the comma-separated id list |

For example: `hook-rejected-stuck:push:cargo-test,check-brick-budget`.

The driver builds these reasons in `hook_repair_step15_reason <op>`, which
prints `orchestration-unavailable` or `hook-rejected-<status>:<op>:<ids>` from
the last `hook_repair_run`, and returns 1 when the failure was not a hook
rejection, so that the step falls back to `commit-failed` or `push-failed`.

`commit-failed` is new. Before #1671 a failed `git commit -m` in step-15 ended
the step through its EXIT trap with the initial reason `aborted`. That case
now reports `commit-failed`. `aborted` remains the reason for any other early
exit that sets no reason of its own.

The reason is built only from the status, the operation and the sanitised
ids. The agent's summary and the hook output never appear in it.

## Hooks in a run's checkout

Issue #2626. A clone or worktree starts with no hooks, so a run's commits and
pushes skipped the repository's checks until something ran
`pre-commit install`. `amplifier-bundle/tools/workflow_repo_hooks.sh` now
installs both hook types where a run's checkout is made, and stops a recipe
push when they are still missing.

`repo_hooks_install [checkout]` does nothing when the checkout has no
`.pre-commit-config.yaml`, or when `pre-commit` and `pre-push` are both
executable in `git rev-parse --git-path hooks`. Otherwise it runs
`pre-commit install --allow-missing-config --hook-type pre-commit --hook-type pre-push`
and prints one `INFO:` line. `--allow-missing-config` is there because the
hooks folder is shared by every worktree of a clone, and a worktree on a
branch without the config must still push. It installs nothing over a configured `core.hooksPath`, and
it does not install the `pre-commit` tool: both cases print a `WARNING:` and
return 0.

It runs at these points:

| Where | When |
|---|---|
| `workflow-worktree.yaml` step-04 | after a worktree is made or reused |
| `consensus-issue-worktree.yaml` | after a worktree is made or reused |
| `autodrive_pr_worktree.sh` | after the PR worktree is made or adopted |
| `commit_with_pre_commit_guard`, `hook_repair_run commit` | before the first commit attempt |
| `amplihack_git::install_repo_hooks` | after `--checkout-repo`, the launcher checkout and a multitask workstream clone or reuse it |

`repo_hooks_require_for_push` returns 1, after an `ERROR:` naming each missing
hook, the hooks directory and the install command, when the checkout has a
`.pre-commit-config.yaml` and either hook is missing. When `core.hooksPath`
is set, the message names that folder as the one that must provide the hook
and gives no install command, since `pre-commit install` refuses to run
then. `hook_repair_run push`
calls it before the first push attempt; on failure it pushes nothing, sets
`HOOK_REPAIR_STATUS=hooks-missing` and step-15 reports
`hooks-missing:push:<ids>`. The plain push steps in `workflow-pr-review.yaml`,
`workflow-finalize.yaml`, `consensus-publish.yaml`,
`consensus-pr-feedback.yaml` and `autodrive-crusty-round.yaml` run the same
check just before `git push`. The push path never installs: it reports and
stops. Those five steps run the helper without first testing that the file
exists, so a bundle that lacks `workflow_repo_hooks.sh` fails the push with
bash's "No such file or directory" rather than pushing unchecked. Only the
install points skip a missing helper, each with a `WARNING:`, since a
missing install is reported again at push time.

The consensus push steps set `push_reason` to `hooks_missing` when the check
stops them, print that they made no push, and end non-zero, as step-15 and
step-18c do. The runner keeps the helper's `ERROR:` with the failed step, and
the run ends there: no pull request is opened for a branch that was never
pushed, and their push recovery, which runs on `push_failed`, does not start.
`push-failure-recovery.yaml` runs the same check in
`push_recovery_snapshot`, before its agent starts, and ends the recovery with
the helper's `ERROR:`; the push command its agent is given carries the check
too. Every agent prompt that tells an agent to push gives
`bash "$AMPLIHACK_HOME/amplifier-bundle/tools/workflow_repo_hooks.sh" require-for-push && git push`,
or `... && git push -u origin HEAD` for a branch with no upstream yet.

The hooks directory is shared. In a linked worktree, `git rev-parse
--git-path hooks` names the common `.git/hooks` of the clone the worktree
belongs to, so installing hooks for a run's worktree also installs them in
that clone. A run started from an operator's own clone therefore leaves
`pre-commit` and `pre-push` in place there, and the operator's later commits
and pushes in that clone run them. The install writes both hook types even
when only one was missing, and `pre-commit install` renames an existing hook
of either type that it did not write to `<hook>.legacy`, then runs it from
the new hook, so that hook still runs.
Nothing is uninstalled when the run ends. To undo it, run
`pre-commit uninstall --hook-type pre-commit --hook-type pre-push` in the
clone, which also restores any `.legacy` hook.

## Exit code 79 is terminal

If any nested `amplihack recipe run` (the fixing recipe or the evaluator)
exits 79, or prints `BLOCKED_TERMINAL orchestration_unavailable`, the driver
returns 79 at once without retrying. The detection is the same as
`autodrive_loop.sh`. Checkpoint steps pass 79 through as their exit code.
Step-15 exits 79 with `reason` `orchestration-unavailable`, and its EXIT trap
still prints `commit_result`. See
[Session-Tree Recursion Control](./session-tree-recursion-control.md).

A planted `BLOCKED_TERMINAL` marker in hook output fails closed: the step
stops rather than continuing.

## Environment variables

| Variable | Default | Purpose |
|---|---|---|
| `AMPLIHACK_BIN` | `amplihack` | binary used for nested `recipe run` calls |
| `WORKFLOW_HOOK_REPAIR_HELPER` | `workflow_hook_repair.sh` in the directory of `RUNTIME_ARTIFACT_HELPER`, then under `amplifier-bundle/tools/` in `AMPLIHACK_HOME`, `REPO_PATH`, the worktree, `~/.copilot` and `~/.amplihack` | path to the driver |
| `WORKFLOW_STAGE_CHANGES_HELPER` | `workflow_stage_changes.sh` in the same directory as the driver | path to the staging helper; for a release-based run the recipe runner sets it at start to the helper in the run's release, so an upgrade during the run does not change it |
| `HOOK_REPAIR_ROUND_RECIPE` | `<bundle>/recipes/hook-rejection-repair.yaml` | path to the fixing recipe |
| `HOOK_REPAIR_HEALTH_RECIPE` | `<bundle>/recipes/loop-health-evaluator.yaml` | path to the evaluator |

`<bundle>` is the parent of the driver's directory, as described in
[Finding the evaluator](#finding-the-evaluator). The two recipe overrides were
added by #1671 and are not in its design; they exist so tests can point the
driver at stub recipes. The helper overrides exist so tests can point at the
repository's own copies.

Each of these variables can make the step run a different program. Anyone who
can set them in the step's environment can already run arbitrary code there,
so they give no further access.

## Residual risks and detection limits

The refusal check compares files, refs and the round's diff. It guards
against an over-eager agent, not a hostile one, and does not detect:

- a push to another branch or a ref change on a branch other than the
  current one, since other branches are not recorded
- deletion of the offending file from the worktree and the index
- suppression forms not in the marker list, such as `#[cfg_attr(..., allow(...))]`,
  `// NOLINT`, `# type: ignore` or `# pylint: disable`
- lint configuration other than the Rust files listed, such as
  `pyproject.toml` `[tool.ruff]`, `.eslintrc*`, `.flake8` or `setup.cfg`
- a weakened hook through what it runs other than a local hook's first
  `entry:` word: arguments after a command name (`bash scripts/check.sh`),
  `package.json` scripts, the pre-commit cache or tools on `PATH`;
  in-repository changes still appear in the fix commit's diff
- a `SKIP` variable already set in the launcher's environment

A ref moved by a parallel session on the current branch or its
remote-tracking ref, or a stash made during a round in another worktree whose
HEAD is the same commit as this one's, refuses the round although the agent
did not make it. This fails closed. Conversely, an agent stash made on a
commit other than HEAD at the start of the round is not seen; making one
means moving HEAD, which is refused in its own right.

A pre-push hook that prints its own `error:` or `fatal:` line with an
excluded marker, such as `error: request timed out`, is classed as
`not_hook`, and the step fails as it did before #1671.

The evaluator is the loop's only terminator, so one that keeps returning
`CONTINUE` runs the loop indefinitely. Its prompt includes the redacted hook
output, so planted text can steer it; steering towards `DONE` or `STUCK`
fails closed. This is tracked in #1675.

`terminal_refusal` in `autodrive_loop.sh`, from which
`hook_repair_terminal_refusal` was copied, still misses the marker under
`pipefail` when a large log follows it. #1674 tracks it.

A `run/reports/` file that the repository already tracks and that the run has
since rewritten is reset in the index but kept on disk, so it stays as an
unstaged modification until someone commits the removal of the tracked
reports. See [Pulling after staging](#pulling-after-staging) for what the
publishing steps do with it; the residue itself is harmless, because the next
run of the helper resets the same path again and no commit can carry it.

## Tests

| Test | Covers |
|---|---|
| `amplifier-bundle/recipes/tests/test-issue-1671-hook-rejection-repair.sh` | staging and exclusions (including private `run/reports/` files, in temporary repositories), classification, id sanitising, redaction, verdict parsing, refusal cases, usage errors, result-line JSON, and the extracted checkpoint and step-15 bodies against a stub `AMPLIHACK_BIN` |
| `tests/integration/issue_1671_hook_rejection_repair_test.rs` | runs the shell test from `cargo test` |
| `amplifier-bundle/recipes/tests/test-issue-2626-run-checkout-hooks.sh` | a fresh clone's first commit and first push run the hooks, a failing hook blocks each, a consensus worktree runs both, `hook_repair_run push` stops on a missing hook, a checkpoint commit runs pre-commit, a repository without a config is left alone, and each of the five plain push lines pushes with both hooks, stops on a missing hook, and stops when the helper itself is absent; with the pre-push hook removed, step-15's push and then the push recovery leave the remote ref unchanged |
| `tests/integration/issue_2626_run_checkout_hooks_test.rs` | runs the #2626 shell test from `cargo test` |
| `crates/amplihack-git/tests/issue_2626_repo_hooks.rs`, `crates/amplihack-cli/src/commands/launch/tests_issue_2626_checkout_hooks.rs` | the Rust installer, and a `--checkout-repo` clone that has both hooks before its first commit |

The stub agent is driven by `STUB_AGENT_ACTION`, a space-separated list of
actions consumed one per agent round (the last repeating), each exactly `fix`,
`noop`, `edit-pre-commit-config` or `move-head`; `STUB_AGENT_BODY`, optional
bash run in the worktree after the action, which the refusal cases use; and
`STUB_VERDICTS`, a space-separated list of verdicts returned in order. The
test honours `WORKFLOW_HOOK_REPAIR_HELPER` and `WORKFLOW_STAGE_CHANGES_HELPER`,
and `ISSUE_1671_KEEP_WORK=1` keeps its temporary directory for debugging.

The behaviours below are fixed by this page rather than by the design. Each
has its own case in the shell test:

| Behaviour | Section |
|---|---|
| the fixing recipe receives no output tail; the hook output reaches it only through the evidence file | [The fixing recipe](#the-fixing-recipe) |
| the result line carries `version` and `evidence_dir`, and `terminal` prints none | [Result line](#result-line) |
| a push is retried unchanged, with no fix commit, when the agent changed nothing | [The repair loop](#the-repair-loop) |
| a rejected fix commit is repaired one level deep, and the step fails with the inner status | [The repair loop](#the-repair-loop) |
| `--fix-message` is required for push and `{hook_ids}` is its only placeholder | [`hook_repair_run`](#hook_repair_run) |
| skipped paths are printed with the prefix `stage_workflow_changes: skipped ` | [Staging rules](#staging-rules) |
| `key=value` and `key: value` redaction covers exactly the listed keys | [Evidence](#evidence) |
| the terminal marker and push classification hold under `set -o pipefail` with large output | [Classifying a failure](#classifying-a-failure) |
| a global `core.hooksPath` change, a lint-staged config, or an edit seen from a subdirectory is refused | [Refusal rules](#refusal-rules) |
| a snapshot that cannot be written ends the step as `stuck` | [Refusal rules](#refusal-rules) |
| an edit to a symlinked hook's target, or an added inline secret-scanner suppression, is refused | [Refusal rules](#refusal-rules) |
| a nested `target/` is skipped only with `CACHEDIR.TAG`, and staging works with nothing tracked | [Staging rules](#staging-rules) |
| the evaluator receives at most 20 history lines, and `HR_DIR/history` keeps them all | [Evaluator inputs](#evaluator-inputs) |
| the evaluator's argv holds neither the hook output nor the history | [Evaluator inputs](#evaluator-inputs) |
| a checkpoint with nothing staged succeeds when the driver is missing | [Where it applies](#where-it-applies) |
| a failed checkpoint prints the hook output once | [Result line](#result-line) |
| push markers are matched only on git's own lines | [Classifying a failure](#classifying-a-failure) |
| the evaluator's inputs, including `loop_clean_token` `HOOK_PASSED` and `loop_agent_working_dir` `HR_DIR` | [Evaluator inputs](#evaluator-inputs) |
| an unresolvable evaluator ends the step as `stuck` before any agent runs | [Finding the evaluator](#finding-the-evaluator) |
| a failed step-15 commit reports `commit-failed`, not `aborted` | [Step-15 reason grammar](#step-15-reason-grammar) |
| `artifact-guard --mode pre-publish` still runs after `stage_workflow_changes` in each of the three steps | [Staging rules](#staging-rules) |
| agent runtime state under `.claude/runtime/` and `.amplihack/` is not committed, and the guard runs again after each round | [The repair loop](#the-repair-loop) |
| a push, stash or ref update made by the agent is refused, and step-15 does not report the branch as pushed | [Refusal rules](#refusal-rules) |
| a local hook's entry script, lint configuration and Cargo lint tables are protected; a dependency edit is not | [Refusal rules](#refusal-rules) |
| an added linter or test suppression, or a `git rm --cached` file, is refused; an edited line that already had a suppression is not | [Refusal rules](#refusal-rules) |
| a first-try success with `TMPDIR` inside the worktree, missing or read-only behaves as the bare command | [Evidence](#evidence) |
| a trailing `fatal:` line and signing failures are `not_hook`, and step-15 reports `commit-failed`; a `fatal:` line inside a hook's output is still repaired | [Classifying a failure](#classifying-a-failure) |
| a stash made in another worktree during a round is not refused | [Refusal rules](#refusal-rules) |
| a git directory that cannot hold the attempt file still yields redacted stderr and `--output` | [Evidence](#evidence) |
| `not_fixable_in_code` with no diff and the same output stops without the evaluator; any difference goes to it | [No-progress stop](#no-progress-stop) |
| lockfiles are staged | [Staging rules](#staging-rules) |
| top-level `run/reports/` stays out of the index whether untracked, pre-staged, rewritten or in a repository with no commit; a staged deletion still commits | [Staging rules](#staging-rules) |
| the TDD checkpoint's scoped add also keeps a pre-staged or rewritten tracked report out of the `wip:` commit, through `unstage_root_run_reports_here` | [Where it applies](#where-it-applies) |
| `workflow-pr-review` step 18c, run whole, commits and pushes the reviewed source with no `run/reports/` path in the commit | [Staging rules](#staging-rules) |
| step 18c on a branch that already tracks a rewritten report, with origin ahead: the pull autostashes, the merge and push land, the report keeps its new bytes on disk and its committed bytes in `HEAD`, and the stash stack is left empty | [Pulling after staging](#pulling-after-staging) |
| `workflow_pull_merge` on its own, against a repository in that state: a commit with two parents, the report's bytes kept, `refs/stash` unchanged and no `.git/rebase-*` directory, with a plain `git pull --rebase` refusing the same fixture as a control | [Pulling after staging](#pulling-after-staging) |
| step 18c with that same rewritten report, where the merge conflicts in another file: the abort brings the report back with its own bytes as an unstaged modification, `refs/stash` and `MERGE_AUTOSTASH` are empty, nothing is pushed and the branch is still checked out | [Pulling after staging](#pulling-after-staging) |
| step-15's commit hook never sees `PRE_COMMIT_ALLOW_NO_CONFIG`; a checkpoint's does without a config | [Where it applies](#where-it-applies) |
| a kept `HR_DIR` holds no unredacted agent or evaluator log | [Evidence](#evidence) |

```bash
bash amplifier-bundle/recipes/tests/test-issue-1671-hook-rejection-repair.sh
cargo test --locked -p amplihack --test integration issue_1671_hook_rejection_repair::
```

## Related references

- [Recipe Push Failure Recovery](./recipe-push-failure-recovery.md): what
  happens after step-15 or step-18c still fails; an agent judges
  whether the change or the environment caused it, and a gate checks the push
- [Loop-Health Evaluator Reference](./loop-health-evaluator.md): the
  `CONTINUE`/`DONE`/`STUCK` contract the loop relies on
- [Auto Drive To Merge Reference](./auto-drive-to-merge.md): the
  `autodrive_loop.sh` loop this driver is modelled on
- [Recipe Executor Environment](./recipe-executor-environment.md): what
  environment bash steps receive
- [Session-Tree Recursion Control](./session-tree-recursion-control.md): the
  exit-79 contract
- [Publish Lockfile Sync](./workflow-publish-lockfile-sync.md): other
  step-15 behaviour
