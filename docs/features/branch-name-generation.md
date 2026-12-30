# Branch Name Generation in default-workflow

**How `default-workflow` decides what to call its branch and its worktree directory.**

---

## Overview

Step 4 of `default-workflow` (`step-04-setup-worktree`, in
`amplifier-bundle/recipes/workflow-worktree.yaml`) has to answer one question before
it can create anything: *what is this branch called?* The answer also names the
worktree directory, at `<main-repo>/worktrees/<branch>`.

Tasks can start with paths, repository names or instructions. Using that prose verbatim can leak a path into the ref and create a second branch even when the task names one.

The recipe resolves the name in order. Rank 2 (scanning the task for a branch it
names) lives in `amplifier-bundle/tools/workflow_branch_name.sh`; ranks 3 and 4 are
computed **inline** in the recipe — see [Why the derived name is inline](#why-the-derived-name-is-inline).

---

## The resolution ladder

| Rank | Source | Result |
| ---- | ------ | ------ |
| 1 | `existing_branch` / `pr_number` context keys | that branch, unchanged |
| 2 | A branch **named in the task description** | that branch, verbatim |
| 3 | The issue number plus a bounded slug | `{branch_prefix}/issue-{issue_number}-{slug}` |
| 4 | Nothing usable | `{branch_prefix}/issue-{issue_number}-{hash}` |

Ranks 1 and 2 are the same rule stated twice: **an explicitly supplied branch wins, and
no competing name is derived alongside it.** Rank 3 keys the name to the work (the
issue), not to the wording of the prompt. Rank 4 uses a short stable hash of the task
rather than its prose.

### Rank 2 — a branch named in the task

Only a fixed set of directives names the branch. Each must open a line, and case is
ignored:

```
Branch: fix/142-band-edge-previous-slice
Branch name: fix/142-band-edge-previous-slice
Branch ref: fix/142-band-edge-previous-slice
BRANCH = fix/142-band-edge-previous-slice

BRANCH — already created and checked out in this worktree:
    fix/142-band-edge-previous-slice
```

The `Branch:`, `Branch name:`, `Branch ref:` and `Branch =` forms take their value
from the same line or, when it is empty, from the next non-blank line. The dash form
(`—`, `–` or `-`, any text, then a closing `:`)
takes its value only from the next non-blank line. Any other line that merely starts
with "Branch" and contains a colon is prose. For example, `Branch coverage is low in
these files: src/foo-bar.rs` names nothing.

Backticks, quotes, brackets and trailing sentence punctuation are stripped from the
value, which is then validated with `git check-ref-format --branch`.

Detection is deliberately conservative, because a false positive hijacks the run:

- The word `branch` must open the line. `Please use the branch fix/9-foo` names nothing.
- The value must contain a `/` or a `-`. `Branch protection rules: enabled` names
  nothing. A genuinely single-word branch is still reachable through the
  `existing_branch` context key, which needs no guessing.
- `main`, `master`, `develop`, `trunk` and `head` are refused. A task that mentions one
  of those is describing the base, not the branch to commit onto.
- Names starting with `origin/`, `refs/` or `heads/` are refused. Created as local
  branches, they would make git report ambiguous refs.
- At most 20 directive lines are examined, so a task full of `Branch:` lines cannot
  stall the step.

When the named branch already exists (locally or on `origin`), the run takes the
existing-branch path and **reuses** it. When it does not exist, it is created under
exactly that name.

The run **refuses** (exit 3 from the helper, which aborts step-04) if the named branch
is checked out in another worktree, meaning any worktree other than the caller checkout
or this run's own `worktrees/<branch>`. Task text must not be able to move a run onto a
branch another session is using. To adopt such a branch on purpose, pass
`-c existing_branch=<ref>`.

### Rank 3 — the bounded, issue-keyed slug

```
{branch_prefix}/issue-{issue_number}-{slug}
```

The slug is built from the task description and bounded on both ends:

- Tokens containing `/`, `\` or `@` — filesystem paths, URLs, `org/repo` slugs, e-mail
  addresses — are dropped whole. They are where `usersyousrcrepo-gws142repo-b`
  came from.
- Tokens longer than 20 characters (identifier blobs, hashes) are dropped.
- A leading `issue <N>` is skipped; the number is already in the branch name.
- Words are joined with `-` **only while the result still fits 24 characters**, so the
  slug always ends on a whole word. Nothing is cut mid-word unless the very first word
  is itself over budget and there is nothing else to say.
- Only the first 64 KB of the task is examined, so the cost does not grow with the
  prompt. With words capped at 20 characters and the slug at 24, the finished ref
  cannot exceed roughly 60 characters.

**Examples:**

| `task_description` | `branch_prefix` | `issue_number` | Generated branch |
| ------------------ | --------------- | -------------- | ---------------- |
| `Add user authentication` | `feat` | `123` | `feat/issue-123-add-user-authentication` |
| `child task` | `fix` | `1134` | `fix/issue-1134-child-task` |
| `Repository: /Users/you/src/repo-g/ws/142/repo-b (GitHub example-org/repo-b).` | `feat` | `142` | `feat/issue-142-repository-github` |
| `  ` (blank) | `feat` | `42` | `feat/issue-42-36a9e7f1` (hash, rank 4) |

### Rank 4 and the last resort

With no usable words at all the tail is a `cksum` of the task — bounded by
construction, stable across re-runs of the same task, and never prose. If the assembled
name still fails `git check-ref-format --branch`, the recipe falls back to
`feat/task-unnamed-<unix-timestamp>`. That last-resort name hardcodes `feat/` rather
than `$branch_prefix` so an invalid or malicious prefix cannot inject through the
fallback.

---

## Configuration

| Context key | Required | Meaning | Default |
| ----------- | -------- | ------- | ------- |
| `task_description` | Yes | The task. Read from the `TASK_DESCRIPTION` environment variable, never from argv. | — |
| `issue_number` | Yes | Issue number, or a local tracking id such as `local-9f2c1a`. | — |
| `branch_prefix` | No | `feat`, `fix`, `docs`, `refactor`, `test`, … | `feat` |
| `existing_branch` | No | Target an existing branch outright (rank 1). | `""` |
| `pr_number` | No | Resolve a PR's head branch (rank 1). | `""` |

Pass `branch_prefix` explicitly to override `feat`. The task's prose is ambiguous. See [Choosing a prefix](#choosing-a-prefix).

---

## Never pipe into an early-exit stage

The derivation bounds its input with a **shell substring**, never `| head -c`. That is
not a style preference; the first version used `head` and it broke CI.

`printf '%s' "$TASK" | head -c 65536 | tr … | sed …` — `head` stops reading once it has
its bytes, so with a task larger than the 64 KiB pipe buffer the producer is left
writing into a closed pipe. It then dies of `SIGPIPE` (status 141), or — where SIGPIPE
is ignored, a disposition that survives `exec` and is common in CI — bash's `printf`
reports `write error: Broken pipe` and returns **1**. `set -o pipefail` promotes either
to the pipeline's status, the command substitution yields `""`, and `set -e` kills
step-04 before it emits any JSON.

```console
$ trap '' PIPE; set -euo pipefail
$ X="$(printf '%s' "$BIG" | head -c 10)"; echo REACHED
bash: printf: write error: Broken pipe          # rc=1, "REACHED" never printed
```

Whether it fires at a given size is a race on the pipe buffer, which is why it was
green on bash 5.3.9 locally and red on the runner's 5.2.21 with a 100 KB task
description. An empty branch name is worse than an ugly one, so: **no pipeline stage
may stop reading before its producer is done.** `tests/issue_1426_branch_name_not_prose.sh`
guards this twice — B6 exercises a 100 KB description end to end, and D4 asserts the
shape, deterministically, on every machine.

---

## Why the derived name is inline

Rank 2 may live in a bundle helper because it is *optional*: when the helper cannot be
found, the run simply does not detect a named branch.
The derived name is not optional. It is the key under which a re-run recognises — and
reuses — the branch and worktree its predecessor registered.

The phase tests run without the bundle. A different fallback name in that environment would prevent a re-run from finding its worktree.

The rule that follows: **a load-bearing value must not change with the environment.**
Anything whose absence would produce a *different* name stays inline in the recipe;
only logic whose absence produces *no* name may be extracted.

`tests/issue_1426_branch_name_not_prose.sh` Part B runs every derived-name case with no
bundle reachable, and pins `fix/issue-1121-reuse-me` explicitly so the two tests cannot
drift apart.

---

## Usage

```bash
amplihack recipe run default-workflow \
  -c task_description="Add user authentication with OAuth" \
  -c branch_prefix="feat" \
  -c repo_path="/path/to/repo"
# Creates branch: feat/issue-123-add-user-authentication
```

Pin the branch explicitly and nothing is derived:

```bash
amplihack recipe run default-workflow \
  -c task_description="$(cat task.txt)" \
  -c existing_branch="fix/142-band-edge-previous-slice" \
  -c repo_path="/path/to/repo"
```

The explicit-branch scan can be run on its own:

```bash
TASK_DESCRIPTION="$(cat task.txt)" \
  bash amplifier-bundle/tools/workflow_branch_name.sh explicit \
    --repo-path /path/to/repo --main-repo /path/to/repo
```

`explicit` prints the named branch, or nothing. Exit codes:

| Code | Meaning |
| ---- | ------- |
| 0 | A branch is named and already exists. Reuse it. |
| 10 | A branch is named and does not exist yet. Create it. |
| 1 | No branch is named. Derive one (rank 3). |
| 2 | Usage error: an unknown flag, or a missing or non-directory path. Also: the worktree base cannot be worked out, or git cannot list the worktrees. |
| 3 | The named branch is checked out in another session's worktree. Refuse. |

Step-04 aborts on any other exit code. If the helper is missing, step-04 prints a
`WARNING` and skips detection. It never skips it silently.

---

## Security considerations

- **No shell injection.** The task text is read from the `TASK_DESCRIPTION` environment
  variable, never interpolated into a command line, so quoting and word-splitting cannot
  be subverted. (This is also why a task description larger than Linux's 128 KB
  `MAX_ARG_STRLEN` cannot reach the helper — but such a description cannot reach the
  recipe's own bash step either.)
- **No path traversal.** `..`, `//` and a trailing `/` are refused before any name is
  used, and `git check-ref-format --branch` is the authority on the rest.
- **No ref-namespace corruption.** Every branch name, derived or explicit, passes
  `git check-ref-format --branch` before it is used in a path or a git invocation. A
  name recovered from the task text is re-validated exactly like one from `gh`.
- **Bounded by construction.** The word length (20), the slug (24) and the amount of
  task text examined (64 KB) are all capped, so directory names cannot grow with the
  prompt.

---

## Why use the task's words?

`workflow-prep` passes the issue number to setup. It supplies no title. A bounded, word-based slug keeps the ref readable without putting a whole sentence into it.

### Choosing a prefix

Pass `-c branch_prefix=fix` to get `fix/issue-N-…`.
- The one structured classification the orchestrator does produce, `task_type` in
  `smart-classify-route.yaml`, has the vocabulary `Q&A | Operations | Investigation |
  Development`. It carries no commit kind, so it cannot supply the prefix either.

<a id="item-6-caller-checkout"></a>

### Branch checked out in the `-w` directory

The caller's checkout may contain unrelated changes that must survive a failed run. When the requested branch is checked out there, `step-04` can give the run a local alias branch,
`<branch>--wt-<n>`, which starts at `origin/<branch>` and has `origin/<branch>` as its
upstream. Later steps push with `git push origin HEAD:<branch>` and look the pull request
up by `<branch>`, so the run updates the branch the task named. The caller's checkout is
left alone.

The alias needs three things of the caller's checkout: no uncommitted changes to tracked
files, `<branch>` present on `origin`, and no local commits missing from
`origin/<branch>`. When one fails, the run stops and the message says which and what to
do. The default branch (`main`, `master`, the target of `origin/HEAD`, or `develop` when
`origin/HEAD` is not set) gets no alias. See
[Caller branch worktree alias](../recipes/issue-1762-caller-branch-worktree-alias.md).

Case `E2` in `tests/issue_1426_branch_name_not_prose.sh` creates a local branch without pushing it. Setup stops because `origin/<branch>` does not exist.
`E2b` checks that no competing `feat/issue-N-<prose>` branch is invented.

---

## Troubleshooting

### The branch is not the one my task named

Check that the directive opens a line (`Branch: …`, not `…use the branch …`), that the
directive is one of the recognised forms above (`Branch:`, `Branch name:`, `Branch ref:`,
`Branch =`, or the dash form), that the value contains a `/` or `-`, and that it is not
`main`/`master`/`develop`. When in doubt, pass `-c existing_branch=<ref>`, which is unambiguous.

### The branch name is shorter than I expected

That is the 24-character slug bound, cut on a word boundary. The full task lives in the
tracking issue and the PR body; the ref only has to be a readable handle.

### Two runs of the same task create conflicting branches

For valid derived names, `tools/workflow_worktree_deconflict.sh` separates concurrent runs that would collide. `tools/workflow_issue_claim_check.sh` stops a second run when an open PR already claims the issue.

### A later part of an issue gets a name with a suffix

The derived name is the same for every part of an issue. When setup is about
to create the branch and `origin` already has a branch of that name, for
example the merged branch of an earlier part, setup creates
`<name>-<suffix>` from the base instead. The new branch has no upstream until
its first push, and the branch on `origin` is left as it is. The JSON of the
`workflow-worktree` setup step has the chosen name in `branch_name` and the
derived one in `derived_branch_name`. The `consensus-issue-worktree` setup step
returns only `branch_name`. To continue the branch on `origin` instead, pass
`existing_branch=<name>`. The rules are in
[`workflow_worktree_deconflict.md`](../../amplifier-bundle/tools/workflow_worktree_deconflict.md).

### The run stops with "cannot set up an alias worktree"

The branch the task named is checked out in the directory passed to `-w`, and the
caller's checkout failed one of the alias checks. The `ERROR` line just above names the
cause: uncommitted changes to tracked files, `origin/<branch>` missing, or commits not on
`origin/<branch>`. Commit and push, push the branch, or discard the changes, then re-run.
If the branch has diverged from `origin/<branch>`, integrate it first with
`git pull --rebase`, because a plain push is rejected as a non-fast-forward.
See [the caller checkout](#item-6-caller-checkout) and [alias diagnostics](../recipes/issue-1762-caller-branch-worktree-alias.md#messages).

### The run still stops with "refusing to use the caller checkout as a recipe task worktree"

Either the named branch is the default branch, which never gets an alias, or
`workflow_caller_branch_alias.sh` was not found, in which case a `WARNING` naming it is
printed first. For the default branch, run the recipe from a checkout on another branch.
For a missing helper, reinstall the bundle with `amplihack install`.

### The name looks like `feat/task-unnamed-1699564800`

`git check-ref-format --branch` rejected the assembled name — most often because
`branch_prefix` is not a valid ref component (a space, a slash, a leading dash), or
because `issue_number` is a local tracking id containing a `:`, which is not legal in
a git ref.

That fallback is keyed to the clock, so it is **not** deterministic: a re-run gets a
different name and therefore a different worktree, and stops recognising the one its
predecessor registered. Pass a `branch_prefix`
and an `issue_number` that form a valid ref, or name the branch outright.

---

## Portability

`workflow_branch_name.sh` targets bash 3.2, the system bash on macOS: no `${VAR,,}`, no
`mapfile`, no associative arrays.

---

## Related documentation

- [Workflow execution guardrails](workflow-execution-guardrails.md)
- `amplifier-bundle/recipes/workflow-worktree.yaml` — `step-04-setup-worktree`, and the
  inline derivation (ranks 3-4)
- `amplifier-bundle/tools/workflow_branch_name.sh` — the explicit-branch scan (rank 2)
- `tests/issue_1426_branch_name_not_prose.sh` — the regression spec
- [Caller branch worktree alias](../recipes/issue-1762-caller-branch-worktree-alias.md)
