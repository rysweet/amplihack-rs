#!/usr/bin/env bash
# Exercise selective fetches against sparse repositories and bare remotes.
set -euo pipefail
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
TOOLS="$(cd -- "$SCRIPT_DIR/../../tools" && pwd -P)"
# shellcheck source=recipe-test-env.sh
. "$SCRIPT_DIR/recipe-test-env.sh"
amplihack_clear_git_repo_env
unset AMPLIHACK_HOME CODEX_HOME
unset AMPLIHACK_CONFIG AMPLIHACK_GIT_AUTHOR_NAME AMPLIHACK_GIT_AUTHOR_EMAIL \
    AMPLIHACK_GIT_COMMITTER_NAME AMPLIHACK_GIT_COMMITTER_EMAIL
WORK="$(mktemp -d -t "fetch-needed-refs.XXXXXX")"
trap 'rm -rf -- "$WORK"' EXIT
export HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/home/.config"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
export LC_ALL=C
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com
export GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com
mkdir -p "$HOME"

git init -q --bare "$WORK/remote.git"
git init -q -b main "$WORK/source"
git -C "$WORK/source" remote add origin "$WORK/remote.git"
printf 'base\n' > "$WORK/source/file"
git -C "$WORK/source" add file
git -C "$WORK/source" commit -qm base
BASE="$(git -C "$WORK/source" rev-parse HEAD)"
for branch in main master develop release; do
    git -C "$WORK/source" push -q origin "HEAD:refs/heads/$branch"
done
printf 'working\n' >> "$WORK/source/file"
git -C "$WORK/source" commit -qam working
TIP="$(git -C "$WORK/source" rev-parse HEAD)"
git -C "$WORK/source" push -q origin HEAD:refs/heads/work
printf 'unrelated\n' >> "$WORK/source/file"
git -C "$WORK/source" commit -qam unrelated
git -C "$WORK/source" push -q origin HEAD:refs/heads/unrelated

fixture() {
    REPO="$WORK/$1"
    git init -q -b local "$REPO"
    git -C "$REPO" remote add origin "$WORK/remote.git"
    git --git-dir="$WORK/remote.git" symbolic-ref HEAD "refs/heads/$2"
}
fetch() { (cd "$REPO" && bash "$TOOLS/workflow_fetch_origin.sh" "$@"); }
refs_equal() {
    local actual
    actual="$(git -C "$REPO" for-each-ref --format='%(refname:strip=3)' refs/remotes/origin | sort)"
    [[ "$actual" == "$1" ]] || { printf 'unexpected refs:\n%s\n' "$actual" >&2; return 1; }
}
for default in main master develop; do
    fixture "fresh-$default" "$default"
    fetch
    refs_equal "$(printf 'HEAD\n%s\n' "$default" | sort)"
    git -C "$REPO" worktree add -q --no-track -b task "$REPO/task" "origin/$default"
    [[ "$(git -C "$REPO/task" rev-parse HEAD)" == "$BASE" ]]
done
fixture continuation main
fetch '' work
refs_equal $'HEAD\nmain\nwork'
git -C "$REPO" worktree add -q --track -b work "$REPO/task" origin/work
[[ "$(git -C "$REPO/task" rev-parse HEAD)" == "$TIP" ]]
[[ "$(git -C "$REPO/task" rev-parse --abbrev-ref '@{upstream}')" == origin/work ]]
fixture explicit main
fetch release work
refs_equal $'release\nwork'
for order in 'master develop' 'main master develop' 'develop master'; do
    fixture "fallback-${order%% *}" missing
    fetch '' '' "$order"
    refs_equal "${order%% *}"
done
fixture dangling develop
git -C "$REPO" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/develop
fetch
refs_equal $'HEAD\ndevelop'
fixture cached main
fetch main
mv "$WORK/remote.git" "$WORK/offline.git"
fetch main
[[ "$(git -C "$REPO" rev-parse origin/main)" == "$BASE" ]]
refs_equal main
mv "$WORK/offline.git" "$WORK/remote.git"

# Execute recipe commands against repositories with no tracking refs.
extract_step() {
    awk -v step="$2" '
      $0 == "  - id: \"" step "\"" { in_step=1; next }
      in_step && /^  - id:/ { exit }
      in_step && /^    command: *\|/ { command=1; next }
      command && /^    [A-Za-z_-]+:/ { command=0 }
      command { sub(/^      /, ""); print }
    ' "$SCRIPT_DIR/../$1" > "$3"
}
extract_step workflow-prep.yaml step-01-prepare-workspace "$WORK/prep.sh"
extract_step workflow-worktree.yaml step-04-setup-worktree "$WORK/worktree.sh"
recipe_fixture() {
    fixture "$@"
    git -C "$REPO" commit -q --allow-empty -m local
    mkdir -p "$REPO/amplifier-bundle"
    ln -s "$TOOLS" "$REPO/amplifier-bundle/tools"
    printf 'amplifier-bundle/\n' >> "$REPO/.git/info/exclude"
}
run_worktree() {
    env -u AMPLIHACK_RUNTIME_ROOT REPO_PATH="$REPO" TASK_DESCRIPTION="${3:-selective fetch}" \
        ISSUE_NUMBER=3598 BRANCH_PREFIX=feat EXISTING_BRANCH="${2:-}" PR_NUMBER="${4:-}" \
        RECIPE_VAR_base_branch="${1:-}" RECIPE_VAR_strict_delivery=false \
        RECIPE_VAR_forbidden_base_branches='' XDG_RUNTIME_DIR="$WORK/runtime" \
        bash "$WORK/worktree.sh" > "$WORK/result.json"
    TREE="$(jq -r .worktree_path "$WORK/result.json")"
}
recipe_fixture preparation main
REPO_PATH="$REPO" SKIP_PRE_AGENT_VALIDATION=true bash "$WORK/prep.sh" > "$WORK/prep.log"
refs_equal ''
for default in main master develop; do
    recipe_fixture "recipe-fresh-$default" "$default"
    run_worktree
    refs_equal "$(printf 'HEAD\n%s\n' "$default" | sort)"
    [[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
done
recipe_fixture recipe-explicit main
run_worktree release
refs_equal release
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]

# Sweeping uses the selected base even without a cached default ref.
recipe_fixture recipe-explicit-sweep main
git -C "$REPO" fetch -q --no-tags --refmap= origin refs/heads/release:refs/heads/stale
git -C "$REPO" worktree add -q "$REPO/worktrees/stale" stale
git -C "$REPO" worktree add -q -b unfinished "$REPO/worktrees/unfinished" stale
printf 'unfinished\n' >> "$REPO/worktrees/unfinished/file"
git -C "$REPO/worktrees/unfinished" commit -qam unfinished
AMPLIHACK_WORKTREE_BASE_REF=local AMPLIHACK_WORKTREE_STALE_SECS=0 run_worktree release
[[ ! -d "$REPO/worktrees/stale" && -d "$REPO/worktrees/unfinished" ]]
if git -C "$REPO" show-ref --verify --quiet refs/heads/stale; then exit 1; fi
refs_equal release

# Without an explicit recipe base, sweeping retains the supplied base ref.
recipe_fixture recipe-inherited-sweep main
git -C "$REPO" worktree add -q -b stale "$REPO/worktrees/stale" local
AMPLIHACK_WORKTREE_BASE_REF=local AMPLIHACK_WORKTREE_STALE_SECS=0 run_worktree
[[ ! -d "$REPO/worktrees/stale" ]]
if git -C "$REPO" show-ref --verify --quiet refs/heads/stale; then exit 1; fi
refs_equal $'HEAD\nmain'

recipe_fixture recipe-existing main
run_worktree release work
refs_equal $'release\nwork'
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]
[[ "$(git -C "$TREE" rev-parse --abbrev-ref '@{upstream}')" == origin/work ]]
recipe_fixture recipe-alias main
git -C "$REPO" fetch -q --no-tags --refmap= origin refs/heads/work:refs/heads/work
git -C "$REPO" switch -q work
refs_equal ''
run_worktree '' work
refs_equal $'HEAD\nmain\nwork'
[[ "$TREE" != "$REPO" && "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]
ALIAS_TREE="$TREE"
run_worktree '' work
[[ "$TREE" == "$ALIAS_TREE" && "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]
refs_equal $'HEAD\nmain\nwork'

# Run the consensus command block with its own base-selection order.
awk '
  /  - id: "step3-setup-worktree"/ { step=1 }
  step && /^      ```bash/ { block=1; next }
  block && /^      ```/ { exit }
  block { sub(/^      /, ""); print }
' "$SCRIPT_DIR/../consensus-issue-worktree.yaml" > "$WORK/consensus.sh"
run_consensus() {
    (cd "$REPO" && env REPO_PATH="$REPO" TASK_DESCRIPTION='selective fetch' \
        ISSUE_NUMBER=3598 EXISTING_BRANCH="${2:-}" PR_NUMBER="${3:-}" \
        RECIPE_VAR_base_branch="${1:-}" WORKTREE_DIR="$REPO/trees" \
        bash "$WORK/consensus.sh") > "$WORK/result.json"
    TREE="$(jq -r .worktree_path "$WORK/result.json")"
}
for default in main master develop; do
    recipe_fixture "consensus-fresh-$default" "$default"
    run_consensus
    refs_equal "$(printf 'HEAD\n%s\n' "$default" | sort)"
    [[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
done
recipe_fixture consensus-fallback missing
run_consensus
refs_equal main
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
recipe_fixture main-fallback missing
run_worktree
refs_equal master
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
recipe_fixture consensus-explicit main
run_consensus release
refs_equal release
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
recipe_fixture consensus-existing main
run_consensus release work
refs_equal $'release\nwork'
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]

# Both recipes fetch the pull ref when its head differs from origin/work.
# The second pull head comes from another bare repository.
git --git-dir="$WORK/remote.git" update-ref refs/pull/41/head "$TIP"
git init -q --bare "$WORK/fork.git"
git -C "$WORK/source" push -q "$WORK/fork.git" HEAD:refs/heads/work
FORK_TIP="$(git -C "$WORK/source" rev-parse HEAD)"
git --git-dir="$WORK/remote.git" fetch -q --no-tags --refmap= "$WORK/fork.git" \
    refs/heads/work:refs/pull/42/head
mkdir -p "$WORK/pr-bin"
cat > "$WORK/pr-bin/gh" <<'SH'
#!/usr/bin/env bash
[[ "$1" == pr && "$2" == view ]] || exit 1
case "$3" in 43) printf 'main\n' ;; *) printf 'work\n' ;; esac
SH
chmod +x "$WORK/pr-bin/gh"
for pr in 41 42; do
    expected="$TIP"; [[ "$pr" != 42 ]] || expected="$FORK_TIP"
    for recipe in main consensus; do
        recipe_fixture "pr-$recipe-$pr" main
        if [[ "$recipe" == main ]]; then
            PATH="$WORK/pr-bin:$PATH" run_worktree '' '' 'selective fetch' "$pr"
        else
            PATH="$WORK/pr-bin:$PATH" run_consensus '' '' "$pr"
        fi
        [[ "$(git -C "$TREE" rev-parse HEAD)" == "$expected" ]]
        refs_equal $'HEAD\nmain'
        [[ "$(git -C "$REPO" rev-parse "refs/amplihack/pull/$pr/head")" == "$expected" ]]
        if git -C "$TREE" rev-parse --verify '@{upstream}' >/dev/null 2>&1; then exit 1; fi
    done
done

# A failed PR refresh keeps recovery available, but reports the actual status,
# sanitised diagnostics and the stale commit used by either recipe.
mkdir "$WORK/failed-pr-bin"
cat > "$WORK/failed-pr-bin/git" <<'SH'
#!/usr/bin/env bash
if [[ "$1" == fetch && "${*: -1}" == +refs/pull/41/head:refs/amplihack/pull/41/head ]]; then
    printf 'fatal: unable to access https://fixture-user:fixture-password@example.invalid/repo?token=fixture-query-secret: connection refused\n' >&2
    printf 'ghp_fixtureSecret1234567890\nAuthorization: Bearer fixture-bearer-secret\n' >&2
    printf 'control:\001hidden\rnext\n' >&2
    exit 73
fi
exec "$FETCH_REAL_GIT" "$@"
SH
chmod +x "$WORK/failed-pr-bin/git"
FETCH_REAL_GIT="$(command -v git)"
export FETCH_REAL_GIT
for recipe in main consensus; do
    recipe_fixture "pr-cached-failure-$recipe" main
    # Cache the old PR head, then advance the remote so recovery is truly stale.
    git --git-dir="$WORK/remote.git" update-ref refs/pull/41/head "$TIP"
    (cd "$REPO" && bash "$TOOLS/workflow_pr_branch.sh" fetch work 41 '') \
        > "$WORK/refresh-ref" 2> "$WORK/refresh.log"
    [[ "$(cat "$WORK/refresh-ref")" == refs/amplihack/pull/41/head ]]
    grep -F 'fetch_status=0 cached_ref=false' "$WORK/refresh.log" >/dev/null
    git --git-dir="$WORK/remote.git" update-ref refs/pull/41/head "$FORK_TIP"
    if [[ "$recipe" == main ]]; then
        PATH="$WORK/failed-pr-bin:$WORK/pr-bin:$PATH" run_worktree '' '' 'selective fetch' 41 2> "$WORK/refresh.log"
    else
        PATH="$WORK/failed-pr-bin:$WORK/pr-bin:$PATH" run_consensus '' '' 41 2> "$WORK/refresh.log"
    fi
    [[ "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]
    [[ "$(git -C "$REPO" rev-parse refs/amplihack/pull/41/head)" == "$TIP" ]]
    grep -F "fetch_status=73 cached_ref=true cached_head=$TIP" "$WORK/refresh.log" >/dev/null
    grep -F 'continuing with local refs for recovery' "$WORK/refresh.log" >/dev/null
    grep -F 'https://REDACTED@example.invalid/repo?token=REDACTED' "$WORK/refresh.log" >/dev/null
    grep -F 'connection refused' "$WORK/refresh.log" >/dev/null
    grep -F 'control:hidden next' "$WORK/refresh.log" >/dev/null
    if grep -E 'fixture-(user|password|query-secret|bearer-secret)|ghp_fixtureSecret' "$WORK/refresh.log"; then exit 1; fi
done
# Without a cached PR ref, report its absence and still leave recovery to callers.
fixture pr-uncached-failure main
(cd "$REPO" && PATH="$WORK/failed-pr-bin:$PATH" bash "$TOOLS/workflow_pr_branch.sh" fetch work 41 '') \
    > "$WORK/refresh-ref" 2> "$WORK/refresh.log"
[[ "$(cat "$WORK/refresh-ref")" == refs/amplihack/pull/41/head ]]
grep -F 'fetch_status=73 cached_ref=false cached_head=unavailable' "$WORK/refresh.log" >/dev/null
git --git-dir="$WORK/remote.git" update-ref refs/pull/41/head "$TIP"

# A fork head named exactly like the selected default base must not move that
# base, including when observed through another linked worktree's shared refs.
git -C "$WORK/source" push -q "$WORK/fork.git" "$FORK_TIP:refs/heads/main"
git --git-dir="$WORK/remote.git" fetch -q --no-tags --refmap= "$WORK/fork.git" \
    refs/heads/main:refs/pull/43/head
for recipe in main consensus; do
    recipe_fixture "pr-same-base-$recipe" main
    fetch main
    git -C "$REPO" worktree add -q --no-track -b observer "$REPO/observer" origin/main
    if [[ "$recipe" == main ]]; then
        PATH="$WORK/pr-bin:$PATH" run_worktree '' '' 'selective fetch' 43
    else
        PATH="$WORK/pr-bin:$PATH" run_consensus '' '' 43
    fi
    [[ "$(git -C "$TREE" rev-parse HEAD)" == "$FORK_TIP" ]]
    [[ "$(git -C "$REPO" rev-parse origin/main)" == "$BASE" ]]
    [[ "$(git -C "$REPO/observer" rev-parse origin/main)" == "$BASE" ]]
    [[ "$(git -C "$REPO" rev-parse refs/amplihack/pull/43/head)" == "$FORK_TIP" ]]
    [[ "$(git -C "$TREE" rev-list --count origin/main..HEAD)" == 2 ]]
    if git -C "$TREE" rev-parse --verify '@{upstream}' >/dev/null 2>&1; then exit 1; fi
    refs_equal $'HEAD\nmain'
done

# Caller-branch aliases also start from the pull head and can be reused and
# fast-forwarded without tracking the unrelated same-named origin branch.
recipe_fixture pr-alias main
fetch main work
git -C "$REPO" switch -q -c work origin/work
PATH="$WORK/pr-bin:$PATH" run_worktree '' '' 'selective fetch' 41
ALIAS_TREE="$TREE"
[[ "$TREE" != "$REPO" && "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]
ALIAS_BRANCH="$(git -C "$TREE" branch --show-current)"
[[ "$(bash "$TOOLS/workflow_remote_branch.sh" "$TREE")" == work ]]
# Reusing an alias from before destination metadata existed repairs it too.
git -C "$REPO" config --local --unset "branch.$ALIAS_BRANCH.amplihack-publish-branch"
for pr in 42 42; do
    PATH="$WORK/pr-bin:$PATH" run_worktree '' '' 'selective fetch' "$pr"
    [[ "$TREE" == "$ALIAS_TREE" && "$(git -C "$TREE" rev-parse HEAD)" == "$FORK_TIP" ]]
    [[ "$(git -C "$REPO" rev-parse origin/work)" == "$TIP" ]]
    if git -C "$TREE" rev-parse --verify '@{upstream}' >/dev/null 2>&1; then exit 1; fi
    [[ "$(git -C "$TREE" config --local --get "branch.$ALIAS_BRANCH.amplihack-publish-branch")" == work ]]
    [[ "$(bash "$TOOLS/workflow_remote_branch.sh" "$TREE")" == work ]]
    refs_equal $'HEAD\nmain\nwork'
done
PR_ALIAS_REPO="$REPO"
PR_ALIAS_SETUP="$(cat "$WORK/result.json")"
# Metadata must name the alias prefix and cannot override another upstream.
git -C "$REPO" config --local "branch.$ALIAS_BRANCH.amplihack-publish-branch" other
[[ "$(bash "$TOOLS/workflow_remote_branch.sh" "$TREE")" == "$ALIAS_BRANCH" ]]
git -C "$REPO" config --local "branch.$ALIAS_BRANCH.amplihack-publish-branch" work
git -C "$REPO" config "branch.$ALIAS_BRANCH.remote" upstream
git -C "$REPO" config "branch.$ALIAS_BRANCH.merge" refs/heads/work
[[ "$(bash "$TOOLS/workflow_remote_branch.sh" "$TREE")" == "$ALIAS_BRANCH" ]]
git -C "$REPO" config --unset "branch.$ALIAS_BRANCH.remote"
git -C "$REPO" config --unset "branch.$ALIAS_BRANCH.merge"

# A remote-only directive selects continuation without a preparatory fetch.
git -C "$WORK/source" push -q origin "$TIP:refs/heads/feat/remote-only"
recipe_fixture recipe-directive main
run_worktree '' '' 'Branch: feat/remote-only'
refs_equal $'HEAD\nfeat/remote-only\nmain'
[[ "$(git -C "$TREE" rev-parse HEAD)" == "$TIP" ]]

# One-name lookups leave tracking refs unchanged for present and absent refs.
fixture branch-lookups main
for branch in feat/remote-only feat/absent; do
    status=0
    (cd "$REPO" && TASK_DESCRIPTION="Branch: $branch" \
        bash "$TOOLS/workflow_branch_name.sh" explicit --repo-path "$REPO" --main-repo "$REPO") \
        > "$WORK/branch" || status=$?
    if [[ "$branch" == feat/remote-only ]]; then [[ "$status" == 0 ]]; else [[ "$status" == 10 ]]; fi
    [[ "$(cat "$WORK/branch")" == "$branch" ]]
    refs_equal ''
done

# Create a remote collision just before the first generated-name lookup.
fixture collision-lookups main
git -C "$REPO" commit -q --allow-empty -m local
git -C "$REPO" worktree add -q -b feat/collision "$REPO/other"
mkdir "$WORK/bin"
REAL_GIT="$(command -v git)"
export REAL_GIT COLLISION_REMOTE="$WORK/remote.git" COLLISION_TIP="$TIP" COLLISION_FIRST="$WORK/collision-first"
cat > "$WORK/bin/git" <<'SH'
#!/usr/bin/env bash
if [[ "$1" == ls-remote && ! -f "$COLLISION_FIRST" ]]; then
    for ref in "$@"; do
        case "$ref" in refs/heads/feat/collision-*)
            printf '%s\n' "$ref" > "$COLLISION_FIRST"
            "$REAL_GIT" --git-dir="$COLLISION_REMOTE" update-ref "$ref" "$COLLISION_TIP"
            ;;
        esac
    done
fi
exec "$REAL_GIT" "$@"
SH
chmod +x "$WORK/bin/git"
resolved="$(PATH="$WORK/bin:$PATH" bash "$TOOLS/workflow_worktree_deconflict.sh" \
    resolve feat/collision "$REPO/task" "$REPO")"
[[ -f "$COLLISION_FIRST" && "refs/heads/$resolved" != "$(cat "$COLLISION_FIRST")" ]]
[[ "$resolved" == feat/collision-* ]]
refs_equal ''

# Publication refreshes only its upstream. A first push needs no upstream fetch.
extract_step workflow-publish.yaml step-15-commit-push "$WORK/publish.sh"
extract_step push-failure-recovery.yaml push_recovery_snapshot "$WORK/snapshot.sh"
extract_step push-failure-recovery.yaml push_recovery_result "$WORK/recovery.sh"
cat > "$WORK/pr-bin/amplihack" <<'SH'
#!/usr/bin/env bash
[[ "$1 $2" == 'hygiene artifact-guard' ]]
SH
chmod +x "$WORK/pr-bin/amplihack"
recipe_fixture publication main
fetch main
git -C "$REPO" worktree add -q --no-track -b publication "$REPO/task" origin/main
TREE="$REPO/task"
SETUP="$(jq -nc --arg path "$TREE" '{worktree_path:$path,branch_name:"publication"}')"
cat > "$REPO/.git/hooks/pre-push" <<'SH'
#!/usr/bin/env bash
printf 'push\n' >> "${FETCH_HOOK_LOG:?}"
SH
chmod +x "$REPO/.git/hooks/pre-push"
export FETCH_HOOK_LOG="$WORK/push-hooks"
run_publish() {
    (cd "$TREE" && env PATH="$WORK/pr-bin:$PATH" REPO_PATH="$REPO" \
        RECIPE_VAR_worktree_setup="$SETUP" RECIPE_VAR_task_description='selective publication' \
        TASK_DESCRIPTION='selective publication' ISSUE_NUMBER='' REMOTE_HOST_TYPE=other \
        bash "$WORK/publish.sh") > "$WORK/publish.json" || return $?
    jq -e '.pushed == "true"' "$WORK/publish.json" >/dev/null
}
publish() {
    run_publish || return $?
    [[ "$(git --git-dir="$WORK/remote.git" rev-parse refs/heads/publication)" == "$(git -C "$TREE" rev-parse HEAD)" ]]
    refs_equal $'main\npublication'
}
printf 'first\n' > "$TREE/change"
publish
mkdir "$WORK/offline-bin"
cat > "$WORK/offline-bin/git" <<'SH'
#!/usr/bin/env bash
[[ "$1" != fetch ]] || exit 1
exec "$REAL_GIT" "$@"
SH
chmod +x "$WORK/offline-bin/git"
printf 'second\n' >> "$TREE/change"
PATH="$WORK/offline-bin:$PATH" publish
[[ "$(wc -l < "$FETCH_HOOK_LOG")" == 2 ]]

# Recovery's snapshot and ancestry verification retain sparse tracking refs.
env REPO_PATH="$REPO" RECIPE_VAR_worktree_setup="$SETUP" \
    bash "$WORK/snapshot.sh" > "$WORK/snapshot.json"
refs_equal $'main\npublication'
AGENT='{"failed":"","cause":"NONE","branch":"publication","evidence":[],"actions":[],"push_result":"not-attempted","explanation":"Already published."}'
env REPO_PATH="$REPO" RECIPE_VAR_worktree_setup="$SETUP" \
    RECIPE_VAR_push_recovery_snapshot="$(cat "$WORK/snapshot.json")" \
    RECIPE_VAR_push_recovery="$AGENT" bash "$WORK/recovery.sh" > "$WORK/recovered.json"
jq -e '.pushed == "true" and .reason == "already-at-head"' "$WORK/recovered.json" >/dev/null
refs_equal $'main\npublication'

# A moved upstream remains a publication ancestry failure.
git -C "$WORK/source" fetch -q --no-tags origin refs/heads/publication
git -C "$WORK/source" checkout -q --detach FETCH_HEAD
printf 'remote\n' > "$WORK/source/remote-change"
git -C "$WORK/source" add remote-change
git -C "$WORK/source" commit -qm remote-change
REMOTE_TIP="$(git -C "$WORK/source" rev-parse HEAD)"
git -C "$WORK/source" push -q origin HEAD:refs/heads/publication
printf 'third\n' >> "$TREE/change"
if publish; then exit 1; fi
[[ "$(jq -r .reason "$WORK/publish.json")" == diverged-upstream:* ]]
[[ "$(git --git-dir="$WORK/remote.git" rev-parse refs/heads/publication)" == "$REMOTE_TIP" ]]

# The shared pull retains autostash, merges the upstream and fetches no other refs.
printf 'unstaged\n' >> "$TREE/change"
BEFORE="$(cat "$TREE/change")"
# shellcheck source=/dev/null
(cd "$TREE" && . "$TOOLS/workflow_stage_changes.sh" && workflow_pull_merge)
[[ "$(cat "$TREE/change")" == "$BEFORE" && -f "$TREE/remote-change" ]]
[[ "$(git -C "$TREE" rev-parse HEAD^2)" == "$REMOTE_TIP" ]]
refs_equal $'main\npublication'

# Auto-drive preparation obtains a remote-only branch without a broad fetch.
recipe_fixture auto-drive main
fetch main
env -u AMPLIHACK_RUNTIME_ROOT bash "$TOOLS/autodrive_pr_worktree.sh" resolve \
    --repo "$REPO" --head work > "$WORK/auto-drive-path"
AUTO_TREE="$(cat "$WORK/auto-drive-path")"
[[ "$(git -C "$AUTO_TREE" rev-parse HEAD)" == "$TIP" ]]
refs_equal $'main\nwork'
env -u AMPLIHACK_RUNTIME_ROOT bash "$TOOLS/autodrive_pr_worktree.sh" resolve \
    --repo "$REPO" --head work > "$WORK/auto-drive-reused"
[[ "$(cat "$WORK/auto-drive-reused")" == "$AUTO_TREE" ]]
refs_equal $'main\nwork'

# Publication and finalisation resolve the prepared base without extra refs.
(cd "$AUTO_TREE" && WORKFLOW_PUBLISH_PR_LIB_ONLY=1 \
    bash -c '. "$1/workflow_publish_pr.sh"; CURRENT_BRANCH=work; RECIPE_VAR_base_branch=main; resolve_pr_base_ref' \
    _ "$TOOLS") > "$WORK/publish-base"
[[ "$(cat "$WORK/publish-base")" == origin/main ]]
extract_step workflow-terminal-state.yaml probe-terminal-state "$WORK/terminal.sh"
env REPO_PATH="$REPO" RECIPE_VAR_repo_path="$AUTO_TREE" RECIPE_VAR_branch_name=work \
    RECIPE_VAR_base_branch=main RECIPE_VAR_base_ref=origin/main \
    bash "$WORK/terminal.sh" > "$WORK/terminal.json"
jq -e '.commits_ahead == "1" and .should_publish == "true"' "$WORK/terminal.json" >/dev/null
refs_equal $'main\nwork'

# Strict issue selection validates an explicit base before worktree setup.
recipe_fixture early-base main
git -C "$REPO" remote set-url origin https://github.com/owner/repo.git
git -C "$REPO" config "url.$WORK/remote.git.insteadOf" https://github.com/owner/repo.git
mkdir "$WORK/base-bin"
cat > "$WORK/base-bin/git" <<'SH'
#!/usr/bin/env bash
# Keep the provider identity separate from the local transport rewrite.
if [[ "$1 $2 $3" == 'remote get-url origin' ]]; then
    exec "$REAL_GIT" config --get remote.origin.url
fi
exec "$REAL_GIT" "$@"
SH
cat > "$WORK/base-bin/gh" <<'SH'
#!/usr/bin/env bash
case "$1 $2" in
    'api --hostname') printf 'open\thttps://github.com/owner/repo/issues/7\n' ;;
    'pr view') printf '{"baseRefName":"release"}\n' ;;
    'pr list')
        jq -nc --arg oid "$PR_HEAD" '[{number:7,url:"https://github.com/owner/repo/pull/7",
          state:"OPEN",headRefName:"work",headRefOid:$oid,baseRefName:"release",
          headRepositoryOwner:{login:"owner"},headRepository:{name:"repo"},isCrossRepository:false}]' ;;
    *) exit 1 ;;
esac
SH
chmod +x "$WORK/base-bin/git" "$WORK/base-bin/gh"
# shellcheck source=/dev/null
(cd "$REPO" && PATH="$WORK/base-bin:$PATH" bash -c '
    . "$1/workflow_issue_tracking.sh"
    select_strict_delivery_issue 7 false owner/repo owner/repo "#7" work release ""
' _ "$TOOLS") > "$WORK/early-issue"
[[ "$(cat "$WORK/early-issue")" == https://github.com/owner/repo/issues/7 ]]
refs_equal release

# Publication adopts another base and makes it available for finalisation.
recipe_fixture adopted-base main
fetch main work
git -C "$REPO" worktree add -q --track -b work "$REPO/task" origin/work
git -C "$REPO" remote set-url origin https://github.com/owner/repo.git
git -C "$REPO" config "url.$WORK/remote.git.insteadOf" https://github.com/owner/repo.git
(cd "$REPO/task" && env PATH="$WORK/base-bin:$PATH" PR_HEAD="$TIP" \
    REMOTE_HOST_TYPE=github ISSUE_NUMBER='' RECIPE_VAR_base_branch='' \
    bash "$TOOLS/workflow_publish_pr.sh") > "$WORK/adopted.json"
jq -e '.base_branch == "release" and .pr_number == "7"' "$WORK/adopted.json" >/dev/null
refs_equal $'HEAD\nmain\nrelease\nwork'
for mode in recorded pull; do
    git -C "$REPO" update-ref -d refs/remotes/origin/release
    # shellcheck source=/dev/null
    (cd "$REPO/task" && PATH="$WORK/base-bin:$PATH" bash -c '
        . "$1/workflow_delivery_inputs.sh"
        if [[ "$2" == recorded ]]; then
            delivery_run_base "" release 7 owner/repo work ""
        else
            delivery_run_base "" "" 7 owner/repo work ""
        fi
    ' _ "$TOOLS" "$mode") > "$WORK/resolved-base"
    [[ "$(cat "$WORK/resolved-base")" == release ]]
    refs_equal $'HEAD\nmain\nrelease\nwork'
done

# Review mode obtains an uncached base without fetching unrelated branches.
mkdir -p "$HOME/.copilot/amplifier-bundle/tools"
cat > "$HOME/.copilot/amplifier-bundle/tools/worktree_setup_path.sh" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$REVIEW_TREE"
SH
mkdir "$WORK/review-bin"
cat > "$WORK/review-bin/amplihack" <<'SH'
#!/usr/bin/env bash
case "$*" in
    'config get review.combined_small_diff') printf 'true\n' ;;
    'config get review.combined_diff_threshold') printf '200\n' ;;
    *) exit 1 ;;
esac
SH
chmod +x "$WORK/review-bin/amplihack"
for selected in '' release; do
    fixture "review-${selected:-default}" develop
    git -C "$REPO" fetch -q --no-tags --refmap= origin refs/heads/work:refs/heads/task
    git -C "$REPO" switch -q task
    result="$(PATH="$WORK/review-bin:$PATH" REVIEW_TREE="$REPO" \
        RECIPE_VAR_base_branch="$selected" bash "$TOOLS/workflow_review_mode_step.sh")"
    [[ "$result" == true ]]
    refs_equal "${selected:-main}"
done

# Missing upstream configuration still fails without fetching other branches.
recipe_fixture no-upstream main
fetch main
# shellcheck source=/dev/null
if (cd "$REPO" && . "$TOOLS/workflow_stage_changes.sh" && workflow_pull_merge); then exit 1; fi
refs_equal main

# Cached unrelated refs remain unchanged when other branches advance remotely.
fixture cached-unrelated main
fetch main
git -C "$REPO" update-ref refs/remotes/origin/unrelated "$BASE"
fetch main work
[[ "$(git -C "$REPO" rev-parse origin/unrelated)" == "$BASE" ]]
refs_equal $'main\nunrelated\nwork'

# Complete the PR alias path through the real commit/push step and PR lookup.
# The pull ref remains isolated until publication, which updates work, never
# work--wt-N, even under push.default=current. Hooks must still run.
REPO="$PR_ALIAS_REPO" TREE="$ALIAS_TREE" SETUP="$PR_ALIAS_SETUP"
git -C "$REPO" config push.default current
cat > "$REPO/.git/hooks/pre-push" <<'SH'
#!/usr/bin/env bash
printf 'alias-push\n' >> "${FETCH_HOOK_LOG:?}"
SH
chmod +x "$REPO/.git/hooks/pre-push"
if git -C "$TREE" rev-parse --verify '@{upstream}' >/dev/null 2>&1; then exit 1; fi
[[ "$(git -C "$REPO" rev-parse origin/work)" == "$TIP" ]]
printf 'published alias work\n' > "$TREE/alias-change"
run_publish
ALIAS_PUBLISHED_HEAD="$(git -C "$TREE" rev-parse HEAD)"
[[ "$(git --git-dir="$WORK/remote.git" rev-parse refs/heads/work)" == "$ALIAS_PUBLISHED_HEAD" ]]
[[ "$(git -C "$TREE" rev-parse --abbrev-ref '@{upstream}')" == origin/work ]]
[[ "$(bash "$TOOLS/workflow_remote_branch.sh" "$TREE")" == work ]]
[[ "$(git -C "$REPO" rev-parse refs/amplihack/pull/42/head)" == "$FORK_TIP" ]]
[[ "$(tail -1 "$FETCH_HOOK_LOG")" == alias-push ]]
if git --git-dir="$WORK/remote.git" show-ref --verify --quiet "refs/heads/$ALIAS_BRANCH"; then exit 1; fi
refs_equal $'HEAD\nmain\nwork'
mkdir "$WORK/alias-publish-bin"
cat > "$WORK/alias-publish-bin/gh" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$ALIAS_PR_CALLS"
[[ "$1 $2" == 'pr list' && " $* " == *' --head work '* ]] || exit 1
jq -nc --arg oid "$ALIAS_PUBLISHED_HEAD" '[{number:42,url:"https://github.com/owner/repo/pull/42",
  state:"OPEN",headRefName:"work",headRefOid:$oid,baseRefName:"main",
  headRepositoryOwner:{login:"owner"},headRepository:{name:"repo"},isCrossRepository:false}]'
SH
chmod +x "$WORK/alias-publish-bin/gh"
git -C "$REPO" remote set-url origin https://github.com/owner/repo.git
git -C "$REPO" config "url.$WORK/remote.git.insteadOf" https://github.com/owner/repo.git
(cd "$TREE" && env PATH="$WORK/alias-publish-bin:$WORK/base-bin:$PATH" \
    ALIAS_PUBLISHED_HEAD="$ALIAS_PUBLISHED_HEAD" ALIAS_PR_CALLS="$WORK/alias-pr-calls" \
    REMOTE_HOST_TYPE=github ISSUE_NUMBER='' RECIPE_VAR_base_branch=main \
    bash "$TOOLS/workflow_publish_pr.sh") > "$WORK/alias-pr.json"
jq -e '.pr_number == "42" and .state == "existing-open-pr" and .terminal_status == "success"' "$WORK/alias-pr.json" >/dev/null
grep -F -- '--head work ' "$WORK/alias-pr-calls" >/dev/null
if grep -F -- "$ALIAS_BRANCH" "$WORK/alias-pr-calls"; then exit 1; fi
printf 'Selective fetch fixtures passed.\n'
