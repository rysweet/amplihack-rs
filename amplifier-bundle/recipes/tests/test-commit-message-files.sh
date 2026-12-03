#!/usr/bin/env bash
# Execute correction commits with messages prepared by a stand-in agent.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd -- "${SCRIPT_DIR}/../../.." && pwd -P)"
# shellcheck source-path=SCRIPTDIR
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

export TMPDIR="${TMPDIR:-${RUNNER_TEMP:-}}"
: "${TMPDIR:?TMPDIR or RUNNER_TEMP must identify the assigned scratch directory}"
WORK="$(mktemp -d "${TMPDIR}/commit-message-files-XXXXXX")"
trap 'rm -rf -- "${WORK:?}"' EXIT
mkdir -p "${WORK}/home" "${WORK}/bin" "${WORK}/tools"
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

# The stand-in reads repository instructions and writes the supplied message.
# Message authorship is separate from the recipe's actual commit command.
cat > "${WORK}/bin/message-agent" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
cat AGENTS.md CONTRIBUTING.md >/dev/null
message_file="$(git rev-parse --git-path autodrive-crusty-commit-message)"
case "$1" in
    supplied) cat "${MESSAGE_INPUT}" > "${message_file}" ;;
    empty) : > "${message_file}" ;;
    missing) rm -f -- "${message_file}" ;;
    *) exit 2 ;;
esac
SH
chmod +x "${WORK}/bin/message-agent"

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
run_case() {
    local name="$1" mode="$2" trailer="$3" repo hooks before status
    repo="${WORK}/${name}/repo"
    mkdir -p "${repo}"
    git init -q --bare "${WORK}/${name}/origin.git"
    git -C "${repo}" init -q
    git -C "${repo}" remote add origin "${WORK}/${name}/origin.git"
    for path in fix.txt staged.txt unstaged.txt; do
        printf 'base\n' > "${repo}/${path}"
    done
    printf 'Read CONTRIBUTING.md before preparing a commit.\n' > "${repo}/AGENTS.md"
    export MESSAGE_INPUT="${WORK}/${name}/expected-message"
    printf 'Correct the reviewed change\n' > "${MESSAGE_INPUT}"
    if [[ "${trailer}" = required ]]; then
        printf 'Include the following trailer in each commit:\nExample-Review: Complete\n' \
            > "${repo}/CONTRIBUTING.md"
        printf '\nExample-Review: Complete\n' >> "${MESSAGE_INPUT}"
    else
        printf 'Use a summary describing the change.\n' > "${repo}/CONTRIBUTING.md"
    fi
    git -C "${repo}" add -- fix.txt staged.txt unstaged.txt AGENTS.md CONTRIBUTING.md
    git -C "${repo}" commit -q -m 'Initial contents'
    git -C "${repo}" push -q -u origin HEAD
    before="$(git -C "${repo}" rev-parse HEAD)"
    hooks="$(git -C "${repo}" rev-parse --absolute-git-dir)/hooks"
    cat > "${hooks}/pre-commit" <<'SH'
#!/usr/bin/env bash
printf 'commit\n' >> "${HOOK_LOG}"
SH
    cat > "${hooks}/pre-push" <<'SH'
#!/usr/bin/env bash
cat >/dev/null
printf 'push\n' >> "${HOOK_LOG}"
SH
    chmod +x "${hooks}/pre-commit" "${hooks}/pre-push"
    export HOOK_LOG="${WORK}/${name}/hooks.log"
    sed -e "s|{{repo_path}}|${repo}|g" \
        -e "s|{{autodrive_launch_tools}}|${WORK}/tools|g" \
        -e 's|{{pr_number}}|7|g' "${WORK}/correction.template" \
        > "${WORK}/${name}/correction.sh"

    printf 'unrelated staged change\n' > "${repo}/staged.txt"
    git -C "${repo}" add -- staged.txt
    printf 'unrelated unstaged change\n' > "${repo}/unstaged.txt"
    (
        cd "${repo}"
        message-agent "${mode}"
        printf 'correction\n' > fix.txt
        # Used by the extracted recipe command.
        # shellcheck disable=SC2034
        fix_paths=(fix.txt)
        # shellcheck source=/dev/null
        . "${WORK}/${name}/correction.sh"
    ) > "${WORK}/${name}/step.log" 2>&1 && status=0 || status=$?

    if [[ "${mode}" = supplied ]]; then
        if [[ "${status}" != 0 ]]; then
            cat "${WORK}/${name}/step.log" >&2
            return 1
        fi
        test "$(git -C "${repo}" rev-list --count "${before}..HEAD")" = 1
        test "$(git -C "${repo}" log -1 --format=%B)" = "$(cat "${MESSAGE_INPUT}")"
        test "$(git -C "${repo}" diff-tree --no-commit-id --name-only -r HEAD)" = fix.txt
        test "$(git -C "${repo}" show HEAD:fix.txt)" = correction
        test "$(git -C "${repo}" diff --cached --name-only)" = staged.txt
        test "$(cat "${HOOK_LOG}")" = "$(printf 'commit\npush')"
    else
        test "${status}" != 0
        test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
        test "$(git -C "${repo}" diff --cached --name-only | LC_ALL=C sort)" \
            = "$(printf 'fix.txt\nstaged.txt')"
    fi
    test "$(git -C "${repo}" show HEAD:staged.txt)" = base
    test "$(git -C "${repo}" show HEAD:unstaged.txt)" = base
    test "$(git -C "${repo}" diff --name-only)" = unstaged.txt
    test "$(cat "${repo}/staged.txt")" = 'unrelated staged change'
    test "$(cat "${repo}/unstaged.txt")" = 'unrelated unstaged change'
    test "$(git -C "${WORK}/${name}/origin.git" rev-parse "$(git -C "${repo}" symbolic-ref HEAD)")" \
        = "$(git -C "${repo}" rev-parse HEAD)"
    echo "PASS: correction commit ${name}"
}

run_case trailer supplied required
run_case summary supplied none
run_case empty empty none
run_case missing missing none
