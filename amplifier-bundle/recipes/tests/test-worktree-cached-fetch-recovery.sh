#!/usr/bin/env bash
# Worktree preparation continues from cached refs after a failed fetch.
set -euo pipefail
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
TOOLS="$(cd -- "$SCRIPT_DIR/../../tools" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=recipe-test-env.sh
. "$SCRIPT_DIR/recipe-test-env.sh"
amplihack_clear_git_repo_env
unset AMPLIHACK_HOME CODEX_HOME AMPLIHACK_BUNDLE_ROOT
WORK="$(mktemp -d -t "cached-fetch-recovery.XXXXXX")"
trap 'rm -rf -- "$WORK"' EXIT
export HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/home/.config"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com
export GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com
mkdir -p "$HOME" "$WORK/bin"
git init -q --bare "$WORK/remote.git"
git init -q -b main "$WORK/source"
git -C "$WORK/source" commit -q --allow-empty -m base
BASE="$(git -C "$WORK/source" rev-parse HEAD)"
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/main
git -C "$WORK/source" commit -q --allow-empty -m unrelated
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/unrelated
git --git-dir="$WORK/remote.git" symbolic-ref HEAD refs/heads/main
awk '
  $0 == "  - id: \"step-04-setup-worktree\"" { step=1; next }
  step && /^  - id:/ { exit }
  step && /^    command: *\|/ { command=1; next }
  command && /^    [A-Za-z_-]+:/ { command=0 }
  command { sub(/^      /, ""); print }
' "$SCRIPT_DIR/../workflow-worktree.yaml" > "$WORK/worktree.sh"
REAL_GIT="$(command -v git)"
export REAL_GIT FETCH_LOG="$WORK/fetches"
cat > "$WORK/bin/git" <<'SH'
#!/usr/bin/env bash
if [[ "$1" == fetch ]]; then
    printf '%s\n' "$*" >> "$FETCH_LOG"
    printf 'fatal: simulated unavailable remote\n' >&2
    exit 73
fi
exec "$REAL_GIT" "$@"
SH
chmod +x "$WORK/bin/git"
for mode in failed-fetch missing-helper; do
    REPO="$WORK/$mode"
    git init -q -b local "$REPO"
    git -C "$REPO" commit -q --allow-empty -m local
    git -C "$REPO" remote add origin "$WORK/remote.git"
    git -C "$REPO" fetch -q --no-tags origin refs/heads/main:refs/remotes/origin/main
    git -C "$REPO" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
    mkdir -p "$REPO/amplifier-bundle/tools"
    if [[ "$mode" == failed-fetch ]]; then
        rmdir "$REPO/amplifier-bundle/tools"
        ln -s "$TOOLS" "$REPO/amplifier-bundle/tools"
    fi
    printf 'amplifier-bundle/\n' >> "$REPO/.git/info/exclude"
    : > "$FETCH_LOG"
    env -u AMPLIHACK_RUNTIME_ROOT PATH="$WORK/bin:$PATH" REPO_PATH="$REPO" \
        TASK_DESCRIPTION='cached fetch recovery' ISSUE_NUMBER=0 BRANCH_PREFIX=feat \
        EXISTING_BRANCH='' PR_NUMBER='' RECIPE_VAR_base_branch='' \
        RECIPE_VAR_strict_delivery=false RECIPE_VAR_forbidden_base_branches='' \
        XDG_RUNTIME_DIR="$WORK/runtime" bash "$WORK/worktree.sh" \
        > "$WORK/result.json" 2> "$WORK/diagnostics"
    TREE="$(jq -r .worktree_path "$WORK/result.json")"
    [[ "$(git -C "$TREE" rev-parse HEAD)" == "$BASE" ]]
    [[ "$(git -C "$REPO" for-each-ref --format='%(refname)' refs/remotes/origin)" == \
        $'refs/remotes/origin/HEAD\nrefs/remotes/origin/main' ]]
    if [[ "$mode" == failed-fetch ]]; then
        [[ "$(wc -l < "$FETCH_LOG")" == 3 ]]
        grep -F 'exit 73' "$WORK/diagnostics" >/dev/null
    else
        [[ ! -s "$FETCH_LOG" ]]
    fi
done
# Repository validation still fails before recovery can create a worktree.
mkdir "$WORK/non-repository"
if REPO_PATH="$WORK/non-repository" bash "$WORK/worktree.sh" > "$WORK/invalid.json" 2> "$WORK/invalid.log"; then
    exit 1
fi
[[ ! -s "$WORK/invalid.json" && ! -d "$WORK/non-repository/worktrees" ]]
