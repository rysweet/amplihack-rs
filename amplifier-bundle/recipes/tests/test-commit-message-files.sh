#!/usr/bin/env bash
# Execute the correction commit example against an isolated repository.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd -- "${SCRIPT_DIR}/../../.." && pwd -P)"
# shellcheck source=recipe-test-env.sh
. "${SCRIPT_DIR}/recipe-test-env.sh"
unset GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_CEILING_DIRECTORIES GIT_COMMON_DIR \
    GIT_DIR GIT_DISCOVERY_ACROSS_FILESYSTEM GIT_INDEX_FILE GIT_INDEX_VERSION \
    GIT_NAMESPACE GIT_OBJECT_DIRECTORY GIT_PREFIX GIT_QUARANTINE_PATH GIT_WORK_TREE \
    GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GH_REPO
unset AMPLIHACK_HOME CODEX_HOME AMPLIHACK_CONFIG \
    AMPLIHACK_GIT_AUTHOR_NAME AMPLIHACK_GIT_AUTHOR_EMAIL \
    AMPLIHACK_GIT_COMMITTER_NAME AMPLIHACK_GIT_COMMITTER_EMAIL
while IFS= read -r git_variable; do
    case "${git_variable}" in GIT_CONFIG_KEY_*|GIT_CONFIG_VALUE_*) unset "${git_variable}" ;; esac
done < <(compgen -e)
unset git_variable

: "${TMPDIR:?TMPDIR must identify the assigned scratch directory}"
WORK="$(mktemp -d "${TMPDIR}/commit-message-files-XXXXXX")"
trap 'rm -rf -- "${WORK:?}"' EXIT
mkdir -p "${WORK}/home" "${WORK}/bin" "${WORK}/tools" "${WORK}/repo"
export HOME="${WORK}/home" XDG_CONFIG_HOME="${WORK}/home/.config"
export GIT_CONFIG_GLOBAL="${HOME}/.gitconfig" GIT_CONFIG_NOSYSTEM=1
export GIT_TERMINAL_PROMPT=0 GIT_PAGER=cat GH_PAGER=cat PAGER=cat
export GIT_AUTHOR_NAME='Example Person' GIT_AUTHOR_EMAIL=example@example.com
export GIT_COMMITTER_NAME="${GIT_AUTHOR_NAME}" GIT_COMMITTER_EMAIL="${GIT_AUTHOR_EMAIL}"
export REPO_PATH="${ROOT}"

# Only the external worktree and artifact checks are stand-ins. Git, the
# identity helper, staging, commit, push and repository hooks run normally.
cat > "${WORK}/tools/autodrive_worktree_guard.sh" <<'SH'
#!/usr/bin/env bash
test "$*" = 'commit-dir 7'
SH
cat > "${WORK}/bin/amplihack" <<'SH'
#!/usr/bin/env bash
test "$*" = 'hygiene artifact-guard --repo . --mode pre-commit'
SH
chmod +x "${WORK}/tools/autodrive_worktree_guard.sh" "${WORK}/bin/amplihack"
export PATH="${WORK}/bin:${PATH}"

# Extract and execute the example rather than reproducing its commit command.
awk '
  /^  - id: "step-04-address-concerns"$/ { step = 1; next }
  step && /^  - id: / { exit }
  step && /^      ```bash$/ { block = 1; next }
  block && /^      ```$/ { exit }
  block { print substr($0, 7) }
' "${ROOT}/amplifier-bundle/recipes/autodrive-crusty-round.yaml" \
    > "${WORK}/correction.template"
test -s "${WORK}/correction.template"
sed -e "s|{{repo_path}}|${WORK}/repo|g" \
    -e "s|{{autodrive_launch_tools}}|${WORK}/tools|g" \
    -e 's|{{pr_number}}|7|g' "${WORK}/correction.template" \
    > "${WORK}/correction.sh"

git init -q --bare "${WORK}/origin.git"
git -C "${WORK}/repo" init -q
git -C "${WORK}/repo" remote add origin "${WORK}/origin.git"
for path in fix.txt staged.txt unstaged.txt; do
    printf 'base\n' > "${WORK}/repo/${path}"
done
git -C "${WORK}/repo" add -- fix.txt staged.txt unstaged.txt
git -C "${WORK}/repo" commit -q -m 'Initial contents'
git -C "${WORK}/repo" push -q -u origin HEAD
before="$(git -C "${WORK}/repo" rev-parse HEAD)"
hooks="$(git -C "${WORK}/repo" rev-parse --absolute-git-dir)/hooks"
cat > "${hooks}/pre-commit" <<'SH'
#!/usr/bin/env bash
printf 'commit\n' >> "${HOME}/hooks.log"
SH
cat > "${hooks}/pre-push" <<'SH'
#!/usr/bin/env bash
cat >/dev/null
printf 'push\n' >> "${HOME}/hooks.log"
SH
chmod +x "${hooks}/pre-commit" "${hooks}/pre-push"

printf 'unrelated staged change\n' > "${WORK}/repo/staged.txt"
git -C "${WORK}/repo" add -- staged.txt
printf 'unrelated unstaged change\n' > "${WORK}/repo/unstaged.txt"
(
    cd "${WORK}/repo"
    printf 'correction\n' > fix.txt
    fix_paths=(fix.txt)
    . "${WORK}/correction.sh"
) > "${WORK}/step.log" 2>&1 || { cat "${WORK}/step.log" >&2; exit 1; }

test "$(git -C "${WORK}/repo" rev-list --count "${before}..HEAD")" = 1
test "$(git -C "${WORK}/repo" diff-tree --no-commit-id --name-only -r HEAD)" = fix.txt
test "$(git -C "${WORK}/repo" show HEAD:fix.txt)" = correction
test "$(git -C "${WORK}/repo" show HEAD:staged.txt)" = base
test "$(git -C "${WORK}/repo" show HEAD:unstaged.txt)" = base
test "$(git -C "${WORK}/repo" diff --cached --name-only)" = staged.txt
test "$(git -C "${WORK}/repo" diff --name-only)" = unstaged.txt
test "$(cat "${WORK}/repo/staged.txt")" = 'unrelated staged change'
test "$(cat "${WORK}/repo/unstaged.txt")" = 'unrelated unstaged change'
test -n "$(git -C "${WORK}/repo" log -1 --format=%s)"
test -z "$(git -C "${WORK}/repo" log -1 --format=%b)"
test "$(cat "${HOME}/hooks.log")" = "$(printf 'commit\npush')"
test "$(git -C "${WORK}/origin.git" rev-parse "$(git -C "${WORK}/repo" symbolic-ref HEAD)")" \
    = "$(git -C "${WORK}/repo" rev-parse HEAD)"
echo 'PASS: correction commit preserves unrelated edits, summary-only messages and hooks'
