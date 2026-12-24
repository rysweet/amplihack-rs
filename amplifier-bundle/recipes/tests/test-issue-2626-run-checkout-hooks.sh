#!/usr/bin/env bash
# Issue #2626: a run's checkout runs the repository's hooks from its first
# commit and its first push.
#
# Each case makes a fresh clone of a local bare remote whose repository has a
# .pre-commit-config.yaml and its own check script. A stand-in `pre-commit` on
# PATH answers `install --hook-type ...` by writing hook scripts that run that
# check script, which records the stage in a marker file and fails while a
# FAIL file exists. The shipped recipe setup steps and helpers run unchanged.
#
#   1 the first commit after step-04 setup in a fresh clone runs pre-commit
#   2 the first push from that worktree runs pre-push
#   3 a worktree made by consensus setup runs both hooks
#   4 hook_repair_run push stops before pushing when a hook is missing
#   5 a checkpoint commit through commit_with_pre_commit_guard runs pre-commit
#   6 a repository with no .pre-commit-config.yaml is left alone
#   7 each plain recipe push line (step-20b, step-18c, consensus step9 and
#     step12, the crusty round) and the push command the goal turn gives the
#     build agent push with the hooks, stop without one, and stop loudly when
#     workflow_repo_hooks.sh itself is absent
#   8 both setup steps warn, naming the helper, when workflow_repo_hooks.sh is
#     absent from the tools they use
#   9 with the pre-push hook removed, step-15's push and then the push
#     recovery (its snapshot step and the push command its agent is given)
#     leave the remote ref unchanged
#
# An optional argument runs one case by number.
set -euo pipefail
if [[ ${ISSUE_2626_ISOLATED:-0} != 1 ]]; then
    exec env -i PATH=/usr/bin:/bin TMPDIR="${TMPDIR:-/tmp}" \
        ISSUE_2626_ISOLATED=1 bash "$0" "$@"
fi
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
SOURCE="$(cd "$SCRIPT_DIR/../../.." && pwd -P)"
TEST_TMP="$(mktemp -d "${TMPDIR:-/tmp}/issue-2626.XXXXXX")"
TEST_TMP="$(cd "$TEST_TMP" && pwd -P)"
trap 'rm -rf -- "$TEST_TMP"' EXIT
export HOME="$TEST_TMP/home" XDG_CONFIG_HOME="$TEST_TMP/config"
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ALLOW_PROTOCOL=file GIT_TERMINAL_PROMPT=0
export AMPLIHACK_GIT_AUTHOR_NAME=Test AMPLIHACK_GIT_AUTHOR_EMAIL=test@example.com
export AMPLIHACK_GIT_COMMITTER_NAME=Test AMPLIHACK_GIT_COMMITTER_EMAIL=test@example.com
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com
mkdir -p "$HOME" "$XDG_CONFIG_HOME" "$TEST_TMP/bin" "$TEST_TMP/bundle/amplifier-bundle/tools"
TOOLS="$TEST_TMP/bundle/amplifier-bundle/tools"
for name in workflow_worktree_sweep workflow_worktree_deconflict workflow_pr_branch \
    workflow_caller_branch_alias workflow_alias_reuse workflow_alias_worktree workflow_default_branch workflow_fast_forward_kept workflow_repo_hooks worktree_setup_path; do
    cp "$SOURCE/amplifier-bundle/tools/$name.sh" "$TOOLS/"
done
export PATH="$TEST_TMP/bin:$PATH"

# The stand-in pre-commit: `install --hook-type <t>...` writes one hook per
# type into git's hooks directory. Each hook runs the repository's check.sh.
cat > "$TEST_TMP/bin/pre-commit" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" >> "${PRE_COMMIT_LOG:?}"
[[ ${1:-} == install ]] || { echo "stub pre-commit: only install is supported" >&2; exit 2; }
shift; types=()
while (($#)); do
    case "$1" in --hook-type|-t) types+=("$2"); shift 2 ;; *) shift ;; esac
done
((${#types[@]})) || types=(pre-commit)
dir="$(git rev-parse --path-format=absolute --git-path hooks)"
mkdir -p "$dir"
for t in "${types[@]}"; do
    printf '#!/usr/bin/env bash\nexec "$(git rev-parse --show-toplevel)/check.sh" %s\n' "$t" > "$dir/$t"
    chmod +x "$dir/$t"
    echo "pre-commit installed at $dir/$t"
done
STUB
chmod +x "$TEST_TMP/bin/pre-commit"

# Extract the shipped setup commands as the 1930 test does.
awk '/^    command: \|/ {body=1;next} body && /^    [A-Za-z_-]+:/ {exit}
     body {sub(/^      /, ""); print}' \
    "$SOURCE/amplifier-bundle/recipes/workflow-worktree.yaml" > "$TEST_TMP/default.sh"
awk '/^      ```bash/ {body=1;next} body && /^      ```/ {exit}
     body {sub(/^      /, ""); print}' \
    "$SOURCE/amplifier-bundle/recipes/consensus-issue-worktree.yaml" > "$TEST_TMP/consensus.sh"
awk '/^  - id: "push_recovery_snapshot"/ {step=1} step && /^    command: \|/ {body=1;next}
     body && /^    [A-Za-z_-]+:/ {exit} body {sub(/^      /, ""); print}' \
    "$SOURCE/amplifier-bundle/recipes/push-failure-recovery.yaml" > "$TEST_TMP/recovery-snapshot.sh"
[[ -s "$TEST_TMP/default.sh" && -s "$TEST_TMP/consensus.sh" && -s "$TEST_TMP/recovery-snapshot.sh" ]]
bash -n "$TEST_TMP/default.sh" "$TEST_TMP/consensus.sh" "$TEST_TMP/recovery-snapshot.sh"

FAILURES=0
die() { echo "ASSERTION FAILED: $*" >&2; return 1; }
markers() { cat "$MARKERS" 2>/dev/null || true; }
remote_ref() { git --git-dir="$REMOTE" rev-parse -q --verify "refs/heads/$1" 2>/dev/null || echo none; }

# fixture <name> [plain]: a bare remote seeded with the repository, and a
# fresh clone of it at $CLONE with no hooks. `plain` leaves out the
# .pre-commit-config.yaml.
fixture() {
    CASE_ROOT="$TEST_TMP/$1"; mkdir -p "$CASE_ROOT"
    export MARKERS="$CASE_ROOT/markers" FAIL_FILE="$CASE_ROOT/FAIL" PRE_COMMIT_LOG="$CASE_ROOT/pre-commit.log"
    : > "$MARKERS"; : > "$PRE_COMMIT_LOG"
    REMOTE="$CASE_ROOT/remote.git"; local seed="$CASE_ROOT/seed"
    git init -q --bare -b main "$REMOTE"
    git init -q -b main "$seed"
    printf 'base\n' > "$seed/base.txt"
    if [[ ${2:-} != plain ]]; then
        printf 'repos: []\n' > "$seed/.pre-commit-config.yaml"
        cat > "$seed/check.sh" <<'CHECK'
#!/usr/bin/env bash
printf '%s\n' "$1" >> "${MARKERS:?}"
if [[ -e ${FAIL_FILE:?} ]]; then echo "fixture check: $1 failed" >&2; exit 1; fi
CHECK
        chmod +x "$seed/check.sh"
    fi
    git -C "$seed" add -A
    git -C "$seed" commit -qm base
    git -C "$seed" remote add origin "$REMOTE"
    git -C "$seed" push -q origin main
    CLONE="$CASE_ROOT/clone"
    git clone -q "$REMOTE" "$CLONE"
    git -C "$CLONE" remote set-head origin main
    local h; for h in pre-commit pre-push; do
        [[ ! -e "$CLONE/.git/hooks/$h" ]] || die "fixture: a fresh clone already has $h"
    done
    export AMPLIHACK_HOME="$TEST_TMP/bundle" AMPLIHACK_RUNTIME_ROOT="$CASE_ROOT/runtime"
    export AMPLIHACK_STATE_DIR="$CASE_ROOT/state" AMPLIHACK_WORKTREE_BASE_REF=origin/main
    export REPO_PATH="$CLONE" WORKTREE_DIR='' EXISTING_BRANCH='' PR_NUMBER=''
    export TASK_DESCRIPTION='run checkout hooks' ISSUE_NUMBER=2626 BRANCH_PREFIX=fix
}

# run_setup <default|consensus>: the shipped setup in the fresh clone; sets WT and BRANCH.
run_setup() {
    (cd "$CLONE" && bash -euo pipefail "$TEST_TMP/$1.sh") \
        > "$CASE_ROOT/setup.json" 2> "$CASE_ROOT/setup.err" \
        || { cat "$CASE_ROOT/setup.err" >&2; die "$1 setup did not finish"; }
    WT="$(jq -r .worktree_path "$CASE_ROOT/setup.json")"
    BRANCH="$(jq -r .branch_name "$CASE_ROOT/setup.json")"
    [[ -d "$WT" && "$WT" != "$CLONE" ]] || die "$1 setup made no linked worktree"
}

edit_and_stage() {
    printf '%s\n' "$2" >> "$1/work.txt"
    git -C "$1" add work.txt
}

# expect_commit_runs_hook <checkout>: a failing pre-commit blocks the first
# commit, then a passing one lets it through; both runs are recorded.
expect_commit_runs_hook() {
    local co="$1" head
    head="$(git -C "$co" rev-parse HEAD)"
    edit_and_stage "$co" first
    touch "$FAIL_FILE"; : > "$MARKERS"
    if git -C "$co" commit -qm first 2> "$CASE_ROOT/commit.err"; then die "a failing pre-commit hook did not block the first commit"; fi
    [[ "$(markers)" == pre-commit ]] || die "the first commit ran no pre-commit hook (markers: '$(markers)')"
    [[ "$(git -C "$co" rev-parse HEAD)" == "$head" ]] || die "the blocked commit moved HEAD"
    rm -f "$FAIL_FILE"; : > "$MARKERS"
    git -C "$co" commit -qm first || die "the commit failed with a passing hook"
    [[ "$(markers)" == pre-commit ]] || die "the passing commit ran no pre-commit hook"
}

# expect_push_runs_hook <checkout> <branch>: a failing pre-push blocks the
# first push with the remote ref unchanged; a passing one publishes.
expect_push_runs_hook() {
    local co="$1" br="$2" before
    before="$(remote_ref "$br")"
    touch "$FAIL_FILE"; : > "$MARKERS"
    if git -C "$co" push -q origin "HEAD:refs/heads/$br" 2> "$CASE_ROOT/push.err"; then die "a failing pre-push hook did not block the first push"; fi
    [[ "$(markers)" == pre-push ]] || die "the first push ran no pre-push hook (markers: '$(markers)')"
    [[ "$(remote_ref "$br")" == "$before" ]] || die "the blocked push changed the remote ref"
    rm -f "$FAIL_FILE"; : > "$MARKERS"
    git -C "$co" push -q origin "HEAD:refs/heads/$br" || die "the push failed with a passing hook"
    [[ "$(markers)" == pre-push ]] || die "the passing push ran no pre-push hook"
    [[ "$(remote_ref "$br")" == "$(git -C "$co" rev-parse HEAD)" ]] || die "the push did not publish HEAD"
}

case_1() {
    fixture first-commit
    run_setup default
    expect_commit_runs_hook "$WT"
    # The clone shares the hooks directory, so its own first commit runs them too.
    expect_commit_runs_hook "$CLONE"
}

case_2() {
    fixture first-push
    run_setup default
    edit_and_stage "$WT" one; git -C "$WT" commit -qm one
    expect_push_runs_hook "$WT" "$BRANCH"
}

case_3() {
    fixture consensus-worktree
    run_setup consensus
    expect_commit_runs_hook "$WT"
    expect_push_runs_hook "$WT" "$BRANCH"
}

# case_4_variant <hook>: with <hook> removed after setup, a recipe-owned push stops.
case_4_variant() {
    local gone="$1" rc=0 before hooks
    fixture "missing-$gone"
    run_setup default
    edit_and_stage "$WT" one; git -C "$WT" commit -q -m one
    hooks="$(git -C "$WT" rev-parse --path-format=absolute --git-path hooks)"
    rm -f "$hooks/$gone"; : > "$PRE_COMMIT_LOG"; : > "$MARKERS"
    before="$(remote_ref "$BRANCH")"
    (
        cd "$WT"
        . "$SOURCE/amplifier-bundle/tools/workflow_hook_repair.sh"
        hook_repair_run push step-15-commit-push --fix-message "fix: hooks" \
            -- git push -q origin "HEAD:refs/heads/$BRANCH" || rc=$?
        printf '%s %s %s\n' "$rc" "$HOOK_REPAIR_STATUS" "$(hook_repair_step15_reason push)"
    ) > "$CASE_ROOT/push.out" 2> "$CASE_ROOT/push.err"
    read -r rc status reason < "$CASE_ROOT/push.out"
    [[ "$rc" != 0 ]] || die "hook_repair_run pushed without the $gone hook"
    [[ "$status" == hooks-missing ]] || die "status is '$status', not hooks-missing"
    [[ "$reason" == "hooks-missing:push:$gone" ]] || die "step-15 reason is '$reason'"
    grep -q "ERROR: not pushing: the $gone hook is missing" "$CASE_ROOT/push.err" \
        || { cat "$CASE_ROOT/push.err" >&2; die "stderr does not name the missing $gone hook"; }
    [[ "$(remote_ref "$BRANCH")" == "$before" ]] || die "the remote ref changed"
    [[ ! -s "$PRE_COMMIT_LOG" && ! -e "$hooks/$gone" ]] || die "the push path installed hooks silently"
    [[ ! -s "$MARKERS" ]] || die "a hook ran although the push was stopped first"
}
case_4() { case_4_variant pre-push; case_4_variant pre-commit; }

# run_guarded <checkout> <op...>: the checkpoint commit helpers as the recipes load them.
run_guarded() {
    local co="$1"; shift
    (
        cd "$co"
        . "$SOURCE/amplifier-bundle/tools/git-identity.sh"
        . "$SOURCE/amplifier-bundle/tools/workflow_hook_repair.sh"
        . "$SOURCE/amplifier-bundle/tools/workflow_checkpoint_commit.sh"
        "$@"
    )
}

case_5() {
    local head
    fixture checkpoint
    # No setup step: the checkpoint is the first thing to touch the clone.
    head="$(git -C "$CLONE" rev-parse HEAD)"
    edit_and_stage "$CLONE" checkpoint
    touch "$FAIL_FILE"; : > "$MARKERS"
    if run_guarded "$CLONE" commit_with_pre_commit_guard -q -m "wip: checkpoint" 2> "$CASE_ROOT/guard.err"; then
        die "a failing pre-commit hook did not stop the checkpoint commit"
    fi
    [[ "$(markers)" == pre-commit ]] || die "the checkpoint commit ran no pre-commit hook"
    [[ "$(git -C "$CLONE" rev-parse HEAD)" == "$head" ]] || die "the stopped checkpoint moved HEAD"
    rm -f "$FAIL_FILE"; : > "$MARKERS"
    run_guarded "$CLONE" commit_with_pre_commit_guard -q -m "wip: checkpoint" 2> "$CASE_ROOT/guard.err" \
        || { cat "$CASE_ROOT/guard.err" >&2; die "the checkpoint commit failed with a passing hook"; }
    [[ "$(markers)" == pre-commit ]] || die "the passing checkpoint ran no pre-commit hook"

    # The same through hook_repair_run commit around a plain git commit, as
    # quick-change and auto-drive-light call it, in another fresh clone: the
    # install in hook_repair_run is the only one on this path.
    fixture checkpoint-repair
    edit_and_stage "$CLONE" checkpoint
    run_guarded "$CLONE" hook_repair_run commit checkpoint-after-implementation \
        -- git commit -q -m "wip: checkpoint" 2> "$CASE_ROOT/guard.err" \
        || { cat "$CASE_ROOT/guard.err" >&2; die "hook_repair_run commit failed"; }
    [[ "$(markers)" == pre-commit ]] || die "hook_repair_run commit ran no pre-commit hook"
}

case_6() {
    local hooks
    fixture no-config plain
    run_setup default
    hooks="$(git -C "$WT" rev-parse --path-format=absolute --git-path hooks)"
    edit_and_stage "$WT" plain
    run_guarded "$WT" commit_with_pre_commit_guard -q -m plain 2> "$CASE_ROOT/guard.err" \
        || { cat "$CASE_ROOT/guard.err" >&2; die "a plain commit failed"; }
    (
        cd "$WT"
        . "$SOURCE/amplifier-bundle/tools/workflow_hook_repair.sh"
        hook_repair_run push step-15-commit-push --fix-message "fix: hooks" \
            -- git push -q origin "HEAD:refs/heads/$BRANCH"
    ) 2> "$CASE_ROOT/push.err" || { cat "$CASE_ROOT/push.err" >&2; die "a repository without a config was stopped"; }
    [[ "$(remote_ref "$BRANCH")" == "$(git -C "$WT" rev-parse HEAD)" ]] || die "the push did not publish"
    [[ ! -s "$PRE_COMMIT_LOG" ]] || die "pre-commit install ran in a repository without a config"
    [[ ! -e "$hooks/pre-commit" && ! -e "$hooks/pre-push" ]] || die "hooks were installed without a config"
}

# push_line <recipe>: the shipped push line, found by its #2626 marker. For
# the goal turn it is the one command the prompt gives the build agent.
push_line() {
    local line
    if [[ $1 == autodrive-goal-turn ]]; then
        line="$(sed -n 's/.*`\(bash [^`]*workflow_repo_hooks\.sh" require-for-push && git push\)`.*/\1/p' \
            "$SOURCE/amplifier-bundle/recipes/$1.yaml")"
        [[ -n "$line" && "$(printf '%s\n' "$line" | wc -l)" -eq 1 ]] || die "$1: expected one gated push command in the prompt"
        printf '%s\n' "${line//'$AMPLIHACK_HOME/amplifier-bundle/tools'/\$TOOLS_DIR}"
        return 0
    fi
    line="$(grep -F '#2626: no push without the hooks' "$SOURCE/amplifier-bundle/recipes/$1.yaml")"
    [[ -n "$line" && "$(printf '%s\n' "$line" | wc -l)" -eq 1 ]] || die "$1: expected one #2626 push line"
    line="${line#"${line%%[![:space:]]*}"}"
    printf '%s\n' "${line//'{{autodrive_launch_tools}}'/\$TOOLS_DIR}"
}

# run_push_line <recipe> <tools-dir>: runs the line in $WT with the variable
# each recipe resolves its tools directory into, then the push that follows it
# in the recipe where the line itself only gates. Prints the exit status.
run_push_line() {
    local recipe="$1" line tail='' rc=0
    line="$(push_line "$recipe")" || return 1
    case "$recipe" in
        workflow-finalize) tail='"${push_cmd[@]}"' ;;
        workflow-pr-review) tail='git push -q origin "HEAD:refs/heads/$BRANCH"' ;;
        consensus-*) tail='exit "$push_rc"' ;;
    esac
    (
        cd "$WT"
        export TOOLS_DIR="$2" WT_TOOL="$2/worktree_setup_path.sh" S="$2/workflow_stage_changes.sh" H="$2"
        # step-18c's line makes a temp file for its push output that a later
        # line of the recipe removes; keep it inside the test's own folder.
        export TMPDIR="$CASE_ROOT"
        export BRANCH current_branch="$BRANCH" remote_branch='' FIRST_PUSH_BRANCH="$BRANCH"
        redact_to_stderr() { "$@" >&2; }; export -f redact_to_stderr
        git config "branch.$BRANCH.remote" origin
        git config "branch.$BRANCH.merge" "refs/heads/$BRANCH"
        # The line ends in a comment, so what follows goes on the next line.
        bash -c "set -u; $line"$'\n'"$tail"
    ) > /dev/null 2> "$CASE_ROOT/$recipe.err" || rc=$?
    echo "$rc"
}

case_7_site() {
    local recipe="$1" hooks before rc
    fixture "push-$recipe"
    run_setup default
    edit_and_stage "$WT" one; git -C "$WT" commit -q -m one
    hooks="$(git -C "$WT" rev-parse --path-format=absolute --git-path hooks)"

    # The helper is absent: no push, and a message naming the missing file.
    before="$(remote_ref "$BRANCH")"
    mkdir -p "$CASE_ROOT/empty-tools"
    rc="$(run_push_line "$recipe" "$CASE_ROOT/empty-tools")"
    [[ "$rc" != 0 ]] || die "$recipe: pushed although workflow_repo_hooks.sh is absent"
    grep -q "workflow_repo_hooks.sh" "$CASE_ROOT/$recipe.err" \
        || { cat "$CASE_ROOT/$recipe.err" >&2; die "$recipe: a missing helper was not reported"; }
    [[ "$(remote_ref "$BRANCH")" == "$before" ]] || die "$recipe: the remote ref changed without the helper"

    # The pre-push hook is missing: no push, and the helper's ERROR.
    mv "$hooks/pre-push" "$CASE_ROOT/pre-push.saved"; : > "$MARKERS"
    rc="$(run_push_line "$recipe" "$TOOLS")"
    [[ "$rc" != 0 ]] || die "$recipe: pushed without the pre-push hook"
    grep -q "ERROR: not pushing: the pre-push hook is missing" "$CASE_ROOT/$recipe.err" \
        || { cat "$CASE_ROOT/$recipe.err" >&2; die "$recipe: stderr does not name the missing hook"; }
    [[ "$(remote_ref "$BRANCH")" == "$before" ]] || die "$recipe: the remote ref changed without the hook"
    [[ ! -s "$MARKERS" ]] || die "$recipe: a hook ran although the push was stopped first"

    # Both hooks in place: the push goes through and runs pre-push.
    mv "$CASE_ROOT/pre-push.saved" "$hooks/pre-push"; : > "$MARKERS"
    rc="$(run_push_line "$recipe" "$TOOLS")"
    [[ "$rc" == 0 ]] || { cat "$CASE_ROOT/$recipe.err" >&2; die "$recipe: the push failed with both hooks"; }
    [[ "$(markers)" == pre-push ]] || die "$recipe: the push ran no pre-push hook (markers: '$(markers)')"
    [[ "$(remote_ref "$BRANCH")" == "$(git -C "$WT" rev-parse HEAD)" ]] || die "$recipe: the push did not publish HEAD"
}
case_7() {
    local r
    for r in workflow-finalize workflow-pr-review consensus-publish consensus-pr-feedback autodrive-crusty-round autodrive-goal-turn; do
        case_7_site "$r"
    done
}

# case_8_variant <default|consensus>: setup with a tools folder that lacks
# workflow_repo_hooks.sh says so, and installs nothing.
case_8_variant() {
    local bundle hooks
    fixture "no-helper-$1"
    bundle="$CASE_ROOT/bundle"; mkdir -p "$bundle/amplifier-bundle/tools"
    cp "$TOOLS"/*.sh "$bundle/amplifier-bundle/tools/"
    rm -f "$bundle/amplifier-bundle/tools/workflow_repo_hooks.sh"
    export AMPLIHACK_HOME="$bundle"
    run_setup "$1"
    grep -q "workflow_repo_hooks.sh" "$CASE_ROOT/setup.err" \
        || { cat "$CASE_ROOT/setup.err" >&2; die "$1 setup skipped the hook install without a warning"; }
    hooks="$(git -C "$WT" rev-parse --path-format=absolute --git-path hooks)"
    [[ ! -s "$PRE_COMMIT_LOG" && ! -e "$hooks/pre-commit" && ! -e "$hooks/pre-push" ]] \
        || die "$1 setup installed hooks without the helper"
}
case_8() { case_8_variant default; case_8_variant consensus; }

# run_recovery_snapshot: the recovery's first step in $WT, as the runner gives
# it the run's worktree_setup. Prints the exit status.
run_recovery_snapshot() {
    local rc=0
    (cd "$WT" && RECIPE_VAR_worktree_setup="$(cat "$CASE_ROOT/setup.json")" \
        bash "$TEST_TMP/recovery-snapshot.sh") > "$CASE_ROOT/snapshot.out" 2> "$CASE_ROOT/snapshot.err" || rc=$?
    echo "$rc"
}

case_9() {
    local hooks before rc line
    fixture recovery
    run_setup default
    edit_and_stage "$WT" one; git -C "$WT" commit -q -m one
    hooks="$(git -C "$WT" rev-parse --path-format=absolute --git-path hooks)"
    mv "$hooks/pre-push" "$CASE_ROOT/pre-push.saved"; : > "$MARKERS"
    before="$(remote_ref "$BRANCH")"

    # step-15's push, as workflow-publish makes it.
    rc=0
    (
        cd "$WT"
        . "$SOURCE/amplifier-bundle/tools/workflow_hook_repair.sh"
        hook_repair_run push step-15-commit-push --fix-message "fix: hooks" \
            -- git push -q origin "HEAD:refs/heads/$BRANCH"
    ) 2> "$CASE_ROOT/push.err" || rc=$?
    [[ "$rc" != 0 ]] || die "step-15 pushed without the pre-push hook"
    [[ "$(remote_ref "$BRANCH")" == "$before" ]] || die "step-15 changed the remote ref"

    # The recovery's snapshot ends the recovery before its agent starts.
    rc="$(run_recovery_snapshot)"
    [[ "$rc" != 0 ]] || { cat "$CASE_ROOT/snapshot.out" >&2; die "the recovery went on without the pre-push hook"; }
    grep -q "ERROR: not pushing: the pre-push hook is missing" "$CASE_ROOT/snapshot.err" \
        || { cat "$CASE_ROOT/snapshot.err" >&2; die "the recovery did not end with the helper's message"; }
    [[ ! -s "$CASE_ROOT/snapshot.out" ]] || die "the recovery wrote a snapshot for its agent"

    # The push command the recovery agent is given stops too.
    line="$(grep -F 'require-for-push && env -u NAME1' "$SOURCE/amplifier-bundle/recipes/push-failure-recovery.yaml")"
    [[ -n "$line" && "$(printf '%s\n' "$line" | wc -l)" -eq 1 ]] || die "expected one checked push command in the recovery prompt"
    line="${line#"${line%%[![:space:]]*}"}"; line="${line//'env -u NAME1 -u NAME2 ... '/env }"; line="${line//'<branch_name>'/$BRANCH}"
    rc=0; (cd "$WT" && bash -c "$line") > /dev/null 2> "$CASE_ROOT/agent-push.err" || rc=$?
    [[ "$rc" != 0 ]] || die "the recovery's push command pushed without the pre-push hook"
    [[ "$(remote_ref "$BRANCH")" == "$before" ]] || die "the recovery changed the remote ref"
    [[ ! -s "$MARKERS" ]] || die "a hook ran although every push was stopped first"

    # With the hook back, the snapshot is written for the agent.
    mv "$CASE_ROOT/pre-push.saved" "$hooks/pre-push"
    rc="$(run_recovery_snapshot)"
    [[ "$rc" == 0 ]] || { cat "$CASE_ROOT/snapshot.err" >&2; die "the recovery snapshot failed with both hooks"; }
    [[ "$(jq -r .linked "$CASE_ROOT/snapshot.out")" == true ]] || die "the snapshot did not record the linked worktree"
}

run_case() {
    echo "--- case $1"
    # Not inside `if`: there set -e would be ignored and a failed check would pass.
    local rc
    set +e; ( set -e; "case_$1" ); rc=$?; set -e
    if ((rc == 0)); then echo "PASS case $1"; else echo "FAIL case $1"; FAILURES=$((FAILURES + 1)); fi
}

if (($#)); then
    for c in "$@"; do run_case "$c"; done
else
    for c in 1 2 3 4 5 6 7 8 9; do run_case "$c"; done
fi
if ((FAILURES)); then echo "$FAILURES case(s) failed" >&2; exit 1; fi
echo "All issue #2626 cases passed"
