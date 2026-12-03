#!/usr/bin/env bash
# Workspace diagnostics run independently of optional validation.
set -euo pipefail
SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source-path=SCRIPTDIR
# shellcheck source=recipe-test-env.sh
. "$SCRIPT_DIR/recipe-test-env.sh"
amplihack_clear_git_repo_env
unset AMPLIHACK_HOME CODEX_HOME
WORK="$(mktemp -d "${TMPDIR:?}/preparation-diagnostics.XXXXXX")"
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
git -C "$WORK/source" commit -q --allow-empty -m unrelated
git -C "$WORK/source" push -q "$WORK/remote.git" HEAD:refs/heads/unrelated
git --git-dir="$WORK/remote.git" symbolic-ref HEAD refs/heads/main
git init -q -b working "$WORK/repo"
git -C "$WORK/repo" commit -q --allow-empty -m local
git -C "$WORK/repo" remote add origin "$WORK/remote.git"
SCENARIO="${2:-available}"
case "$SCENARIO" in
    unavailable)
        git -C "$WORK/repo" fetch -q --no-tags origin refs/heads/main:refs/remotes/origin/main
        mv "$WORK/remote.git" "$WORK/unavailable.git" ;;
    credential-remote|legacy-credential-remote)
        DOMAIN=dev.azure.com
        [[ "$SCENARIO" != legacy-credential-remote ]] || DOMAIN=example.visualstudio.com
        REMOTE_URL="https://fixture-user:fixture-value@$DOMAIN/example/project/_git/repo"
        git -C "$WORK/repo" config "url.$WORK/remote.git.insteadOf" "$REMOTE_URL"
        git -C "$WORK/repo" remote set-url origin "$REMOTE_URL" ;;
esac
printf 'changed\n' > "$WORK/repo/change"
BEFORE="$(git -C "$WORK/repo" show-ref)"
awk '
  $0 == "  - id: \"step-01-prepare-workspace\"" { step=1; next }
  step && /^  - id:/ { exit }
  step && /^    command: *\|/ { command=1; next }
  command && /^    [A-Za-z_-]+:/ { command=0 }
  command { sub(/^      /, ""); print }
' "$SCRIPT_DIR/../workflow-prep.yaml" > "$WORK/preparation.sh"
REAL_GIT="$(command -v git)"
export REAL_GIT GIT_CALLS="$WORK/git-calls" SCENARIO
cat > "$WORK/bin/git" <<'SH'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$GIT_CALLS"
if [[ "$1" == status && "$SCENARIO" == failed-status ]]; then
    printf 'fatal: simulated status failure\n' >&2
    exit 128
fi
exec "$REAL_GIT" "$@"
SH
chmod +x "$WORK/bin/git"
PATH="$WORK/bin:$PATH" REPO_PATH="$WORK/repo" SKIP_PRE_AGENT_VALIDATION="${1:?}" \
    bash "$WORK/preparation.sh" > "$WORK/output" 2> "$WORK/errors"
[[ "$(cat "$GIT_CALLS")" == $'rev-parse --is-inside-work-tree\nstatus\nbranch --show-current' ]]
[[ "$(git -C "$WORK/repo" show-ref)" == "$BEFORE" ]]
if [[ "$SCENARIO" == unavailable ]]; then
    [[ "$(git -C "$WORK/repo" for-each-ref --format='%(refname)' refs/remotes/origin)" == refs/remotes/origin/main ]]
else
    [[ -z "$(git -C "$WORK/repo" for-each-ref refs/remotes/origin)" ]]
fi
[[ "$(git -C "$WORK/repo" symbolic-ref --short HEAD)" == working ]]
[[ "$(git -C "$WORK/repo" status --porcelain)" == '?? change' ]]
if grep -Eq 'fixture-user|fixture-value|https://' "$WORK/output" "$WORK/errors"; then exit 1; fi
if [[ "$SCENARIO" == failed-status ]]; then
    [[ -s "$WORK/errors" ]]
fi
