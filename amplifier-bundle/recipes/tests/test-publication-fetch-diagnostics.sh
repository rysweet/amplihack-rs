#!/usr/bin/env bash
# Publication sanitises failed fetches and pushes while retaining cached refs.
set -euo pipefail
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
TOOLS="$(cd -- "$SCRIPT_DIR/../../tools" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=recipe-test-env.sh
. "$SCRIPT_DIR/recipe-test-env.sh"
amplihack_clear_git_repo_env
unset AMPLIHACK_HOME CODEX_HOME
unset AMPLIHACK_CONFIG AMPLIHACK_GIT_AUTHOR_NAME AMPLIHACK_GIT_AUTHOR_EMAIL \
    AMPLIHACK_GIT_COMMITTER_NAME AMPLIHACK_GIT_COMMITTER_EMAIL
WORK="$(mktemp -d -t "publication-diagnostics.XXXXXX")"
trap 'rm -rf -- "$WORK"' EXIT
export HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/home/.config"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com
export GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com
mkdir -p "$HOME" "$WORK/bin"
git init -q --bare "$WORK/remote.git"
git init -q -b main "$WORK/source"
git -C "$WORK/source" commit -q --allow-empty -m base
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/main
git -C "$WORK/source" commit -q --allow-empty -m working
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/work
git -C "$WORK/source" commit -q --allow-empty -m unrelated
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/unrelated
REPO="$WORK/repo"
git init -q -b local "$REPO"
git -C "$REPO" remote add origin "$WORK/remote.git"
git -C "$REPO" fetch -q --no-tags origin \
    refs/heads/main:refs/remotes/origin/main refs/heads/work:refs/remotes/origin/work
git -C "$REPO" worktree add -q --track -b work "$WORK/tree" origin/work
mkdir -p "$REPO/amplifier-bundle"
ln -s "$TOOLS" "$REPO/amplifier-bundle/tools"
awk '
  $0 == "  - id: \"step-15-commit-push\"" { step=1; next }
  step && /^  - id:/ { exit }
  step && /^    command: *\|/ { command=1; next }
  command && /^    [A-Za-z_-]+:/ { command=0 }
  command { sub(/^      /, ""); print }
' "$SCRIPT_DIR/../workflow-publish.yaml" > "$WORK/publish.sh"
REAL_GIT="$(command -v git)"
export REAL_GIT FETCH_LOG="$WORK/fetches"
cat > "$WORK/bin/git" <<'SH'
#!/usr/bin/env bash
case "$1" in
    fetch)
        printf '%s\n' "$*" >> "$FETCH_LOG"
        printf 'fatal: fetch http://fixture-user:fixture-value@example.invalid/repo\n' >&2
        exit 71 ;;
    push)
        if [[ "$PUBLISH_MODE" == failed-push ]]; then
            printf 'fatal: push https://fixture-user:fixture-value@example.invalid/repo\n' >&2
            exit 72
        fi ;;
esac
exec "$REAL_GIT" "$@"
SH
cat > "$WORK/bin/amplihack" <<'SH'
#!/usr/bin/env bash
[[ "$1 $2" == 'hygiene artifact-guard' ]]
SH
chmod +x "$WORK/bin/git" "$WORK/bin/amplihack"
SETUP="$(jq -nc --arg path "$WORK/tree" '{worktree_path:$path,branch_name:"work"}')"
for mode in cached-fetch failed-push; do
    git -C "$WORK/tree" commit -q --allow-empty -m "$mode"
    : > "$FETCH_LOG"
    status=0
    (cd "$WORK/tree" && env PATH="$WORK/bin:$PATH" PUBLISH_MODE="$mode" \
        REPO_PATH="$REPO" RECIPE_VAR_worktree_setup="$SETUP" \
        RECIPE_VAR_base_branch=main TASK_DESCRIPTION='publication diagnostics' \
        ISSUE_NUMBER='' REMOTE_HOST_TYPE=other bash "$WORK/publish.sh") \
        > "$WORK/result.json" 2> "$WORK/diagnostics" || status=$?
    [[ "$(cat "$FETCH_LOG")" == 'fetch --no-tags origin +refs/heads/work:refs/remotes/origin/work' ]]
    [[ "$(git -C "$REPO" for-each-ref --format='%(refname)' refs/remotes/origin)" == \
        $'refs/remotes/origin/main\nrefs/remotes/origin/work' ]]
    grep -F 'http://REDACTED@example.invalid/repo' "$WORK/diagnostics" >/dev/null
    if grep -E 'fixture-user|fixture-value' "$WORK/result.json" "$WORK/diagnostics"; then exit 1; fi
    if [[ "$mode" == cached-fetch ]]; then
        [[ "$status" == 0 ]]
        jq -e '.pushed == "true" and .reason == "pushed"' "$WORK/result.json" >/dev/null
        PUBLISHED="$(git --git-dir="$WORK/remote.git" rev-parse refs/heads/work)"
        [[ "$PUBLISHED" == "$(git -C "$WORK/tree" rev-parse HEAD)" ]]
    else
        [[ "$status" == 72 ]]
        jq -e '.pushed == "false" and (.reason | startswith("push-failed:")) and
            (.reason | contains("https://REDACTED@example.invalid/repo"))' "$WORK/result.json" >/dev/null
        grep -F 'https://REDACTED@example.invalid/repo' "$WORK/diagnostics" >/dev/null
        [[ "$(git --git-dir="$WORK/remote.git" rev-parse refs/heads/work)" == "$PUBLISHED" ]]
    fi
done
