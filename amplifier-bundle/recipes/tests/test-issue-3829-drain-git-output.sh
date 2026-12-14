#!/usr/bin/env bash
# Run the shipped recipe steps against real Git output larger than a pipe buffer.
# RECIPE_DIR may point at scratch recipe copies for old-reader regression checks.
# Each step body runs as the recipe runner starts it: plain `bash <file>`, with
# only the shell options the step sets itself.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
RECIPES="${RECIPE_DIR:-${SCRIPT_DIR}/..}"
TOOLS="${SCRIPT_DIR}/../../tools"

if [[ "${1:-}" != --isolated ]]; then
  for tool in git bash jq awk; do
    command -v "$tool" >/dev/null || { echo "Required tool missing: $tool" >&2; exit 2; }
  done
  umask 022
  base="${TMPDIR:-/tmp}"
  scratch="$(mktemp -d "${base%/}/issue-3829.XXXXXX")"
  trap 'rm -rf -- "${scratch:?}"' EXIT
  # Git and the steps print resolved paths, so compare against the resolved scratch path.
  scratch="$(cd "$scratch" && pwd -P)"
  mkdir -p "$scratch/home"
  env -i PATH="$PATH" HOME="$scratch/home" TMPDIR="$scratch" ISSUE_3829_SCRATCH="$scratch" \
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 \
    GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com \
    GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com \
    RECIPE_DIR="$RECIPES" bash "$SCRIPT_DIR/$(basename "$0")" --isolated
  exit $?
fi

# The inner half writes fixtures only into the scratch folder the outer half made and removes.
if [[ -z "${ISSUE_3829_SCRATCH:-}" || "${TMPDIR:-}" != "$ISSUE_3829_SCRATCH" || ! -d "$ISSUE_3829_SCRATCH/home" ]]; then
  echo "--isolated is internal: run this file without arguments" >&2
  exit 2
fi
ROOT="$TMPDIR"
export REPO_PATH="$ROOT/repo" EXISTING_BRANCH=reuse
export WORKTREE_DIR="$ROOT/worktrees" AMPLIHACK_BUNDLE_ROOT="$ROOT/bundle"
mkdir -p "$REPO_PATH" "$ROOT/bundle/amplifier-bundle/tools" "$ROOT/bin"
cp "$TOOLS/workflow_pr_branch.sh" "$ROOT/bundle/amplifier-bundle/tools/"
cd "$REPO_PATH"
REAL_GIT="$(command -v git)"
export REAL_GIT FAIL_GIT=""
git init -q -b main
git commit -q --allow-empty -m initial
TARGET="$ROOT/a-target"
git worktree add -q -b reuse "$TARGET"
# These are real registered worktrees sorted after the matching branch.
printf -v padding '%200s' ''
padding="${padding// /x}"
for ((number=0; number<384; number++)); do
  printf -v suffix '%04d' "$number"
  git worktree add -q --detach --no-checkout "$ROOT/z-$suffix-$padding"
done
git worktree list --porcelain | awk '
  seen { print }
  $0 == "branch refs/heads/reuse" { seen=1 }
' > "$ROOT/after-match"
bytes="$(wc -c < "$ROOT/after-match")"
[[ "$bytes" -gt 65536 ]] || { echo "Fixture does not exceed a pipe buffer" >&2; exit 2; }
echo "Real Git output after the match: $bytes bytes"

# Preserve real output, then inject a producer error after a valid match.
cat > "$ROOT/bin/git" <<'WRAPPER'
#!/usr/bin/env bash
"$REAL_GIT" "$@"
rc=$?
if [[ "$*" == "$FAIL_GIT" ]]; then echo "fatal: injected failure for issue 3829" >&2; exit 42; fi
exit "$rc"
WRAPPER
chmod +x "$ROOT/bin/git"
export PATH="$ROOT/bin:$PATH"

# Extract the command text from the recipes rather than duplicate their readers.
awk '/    command: \|/ { body=1; next }
     body && /    output:/ { exit }
     body { print substr($0, 7) }' "$RECIPES/workflow-worktree.yaml" > "$ROOT/default.sh"
awk '/      ```bash/ { body=1; next }
     body && /      ```/ { exit }
     body { print substr($0, 7) }' "$RECIPES/consensus-issue-worktree.yaml" > "$ROOT/consensus.sh"
awk '/  - id: "ops-file-change-check"/ { step=1 }
     step && /    command: \|/ { body=1; next }
     body && /    output:/ { exit }
     body { print substr($0, 7) }' "$RECIPES/smart-execute-routing.yaml" > "$ROOT/operations.sh"
for step in default consensus operations; do
  [[ -s "$ROOT/$step.sh" ]] || { echo "Missing recipe step: $step" >&2; exit 2; }
done

failures=0
cases=0
fail() {
  echo "  FAIL: $*" >&2
  if [[ -s "$ROOT/stderr" ]]; then
    echo "  step stderr (last 20 lines):" >&2
    tail -n 20 "$ROOT/stderr" | sed 's/^/    /' >&2
  fi
  failures=$((failures + 1))
}
expect() { [[ "$1" == "$2" ]] || fail "$3: expected '$2', got '$1'"; }
expect_stderr() { grep -qF -- "$1" "$ROOT/stderr" || fail "$2: stderr does not contain '$1'"; }
run_body() {
  if bash "$1" > "$ROOT/stdout" 2> "$ROOT/stderr"; then
    rc=0
  else
    rc=$?
  fi
}
finish_case() {
  cases=$((cases + 1))
  if [[ "$failures" == "$before" ]]; then echo "PASS: $1"; else echo "FAIL: $1"; fi
}

before=$failures
for step in default consensus; do
  run_body "$ROOT/$step.sh"
  expect "$rc" 0 "$step large-output lookup exit"
  actual="$(jq -r '.worktree_path' "$ROOT/stdout")"
  expect "$actual" "$TARGET" "$step reused worktree"
done
finish_case 'existing branch lookup drains large output'

before=$failures
export FAIL_GIT='worktree list --porcelain'
for step in default consensus; do
  run_body "$ROOT/$step.sh"
  expect "$rc" 1 "$step producer failure exit"
  expect "$(cat "$ROOT/stdout")" '' "$step stops before output"
  expect_stderr 'git worktree list failed' "$step names the failed Git command"
done
export FAIL_GIT=''
finish_case 'Git failure after the match stops the step'

before=$failures
git worktree add -q --force "$ROOT/b-target" reuse
for step in default consensus; do
  # Keep the step's own shell options: only the default step sets any.
  grep -x 'set -euo pipefail' "$ROOT/$step.sh" > "$ROOT/lookup.sh" || true
  awk '/WT_LIST="\$\(git worktree list/ { body=1 }
       body { print }
       body && /<<<"\$WT_LIST"\)"$/ { exit }' "$ROOT/$step.sh" >> "$ROOT/lookup.sh"
  grep -q 'EXISTING_WT=' "$ROOT/lookup.sh" || fail "$step lookup not found in the step"
  printf '\nprintf "%%s" "$EXISTING_WT"\n' >> "$ROOT/lookup.sh"
  export BRANCH_NAME=reuse
  run_body "$ROOT/lookup.sh"
  expect "$rc" 0 "$step first-match exit"
  expect "$(cat "$ROOT/stdout")" "$TARGET" "$step first match"
  export BRANCH_NAME=absent
  run_body "$ROOT/lookup.sh"
  expect "$rc" 0 "$step no-match exit"
  expect "$(cat "$ROOT/stdout")" '' "$step no match"
done
finish_case 'lookup keeps the first match and handles no match'

before=$failures
printf -v padding '%100s' ''
padding="${padding// /x}"
for ((number=0; number<900; number++)); do
  printf -v suffix '%04d' "$number"
  : > "file-$suffix-$padding"
done
run_body "$ROOT/operations.sh"
expect "$rc" 0 'untracked files exit'
expect "$(cat "$ROOT/stdout")" true 'untracked files detected'
git add .
git commit -q -m files
for file in file-*; do printf 'changed\n' > "$file"; done
run_body "$ROOT/operations.sh"
expect "$rc" 0 'changed files exit'
expect "$(cat "$ROOT/stdout")" true 'changed files detected'
for command in 'diff --name-only' 'ls-files --others --exclude-standard'; do
  export FAIL_GIT="$command"
  run_body "$ROOT/operations.sh"
  expect "$rc" 1 "$command producer failure exit"
  expect "$(cat "$ROOT/stdout")" '' "$command stops before output"
  expect_stderr "git $command failed" "$command names the failed Git command"
  expect_stderr 'fatal: injected failure' "$command keeps Git's own message"
done
export FAIL_GIT=''
finish_case 'changed and untracked checks drain writers and preserve errors'
echo "issue 3829: $cases cases, $failures failed assertions"
[[ "$failures" == 0 ]]
