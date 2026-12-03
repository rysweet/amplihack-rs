#!/usr/bin/env bash
# Execute recipe commits with messages prepared by a stand-in agent.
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
case "$*" in
    'hygiene artifact-guard --repo . --mode pre-commit'|\
    'hygiene artifact-guard --repo . --mode pre-publish') exit 0 ;;
    *) exit 2 ;;
esac
SH
chmod +x "${WORK}/tools/autodrive_worktree_guard.sh" "${WORK}/bin/amplihack"
export PATH="${WORK}/bin:${PATH}"

# The stand-in reads repository instructions and writes the supplied message.
# Message authorship is separate from the recipe's actual commit command.
cat > "${WORK}/bin/message-agent" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
cat AGENTS.md CONTRIBUTING.md >/dev/null
message_file="$(git rev-parse --git-path "${2:-autodrive-crusty-commit-message}")"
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

# Use the installed-bundle fallback under the private HOME, so steps with no
# REPO_PATH lookup still resolve the real staging and identity helpers.
mkdir -p "${HOME}/.copilot/amplifier-bundle"
ln -s "${ROOT}/amplifier-bundle/tools" "${HOME}/.copilot/amplifier-bundle/tools"

extract_step() {
    local recipe="$1" id="$2" kind="$3"
    awk -v id="${id}" -v kind="${kind}" '
      $0 == "  - id: \"" id "\"" { step = 1; next }
      step && /^  - id: / { exit }
      step && kind == "command" && /^    command: \|$/ { body = 1; next }
      step && kind == "example" && /^[[:space:]]+```bash$/ {
        body = 1; indent = index($0, "`") - 1; next
      }
      body && kind == "example" && /^[[:space:]]+```$/ { exit }
      body && kind == "example" { print substr($0, indent + 1); next }
      body {
        if (substr($0, 1, 6) == "      ") { print substr($0, 7); next }
        if ($0 ~ /^[[:space:]]*$/) { print ""; next }
        exit
      }
    ' "${ROOT}/amplifier-bundle/recipes/${recipe}.yaml"
}

run_site_case() {
    local recipe="$1" id="$2" message="$3" kind="$4" mode="$5"
    local folder repo before status hooks
    folder="${WORK}/${recipe}-${mode}"
    repo="${folder}/task"
    mkdir -p "${folder}/main"
    git init -q --bare "${folder}/origin.git"
    git -C "${folder}/main" init -q
    printf 'base\n' > "${folder}/main/fix.txt"
    printf 'Read CONTRIBUTING.md before preparing a commit.\n' > "${folder}/main/AGENTS.md"
    export MESSAGE_INPUT="${folder}/expected-message"
    printf 'Update the reviewed implementation\n' > "${MESSAGE_INPUT}"
    if [[ "${mode}" = summary ]]; then
        printf 'Use a summary describing the change.\n' > "${folder}/main/CONTRIBUTING.md"
    else
        printf 'Include Example-Review: Complete in each commit.\n' > "${folder}/main/CONTRIBUTING.md"
        printf '\nExample-Review: Complete\n' >> "${MESSAGE_INPUT}"
    fi
    git -C "${folder}/main" add -- fix.txt AGENTS.md CONTRIBUTING.md
    git -C "${folder}/main" commit -q -m 'Initial contents'
    git -C "${folder}/main" remote add origin "${folder}/origin.git"
    git -C "${folder}/main" worktree add -q -b task "${repo}"
    git -C "${repo}" push -q -u origin HEAD
    before="$(git -C "${repo}" rev-parse HEAD)"
    export HOOK_LOG="${folder}/hooks.log"
    if [[ "${mode}" = supplied || "${mode}" = summary ]]; then
        hooks="$(git -C "${folder}/main" rev-parse --absolute-git-dir)/hooks"
        cat > "${hooks}/pre-commit" <<'SH'
#!/usr/bin/env bash
printf 'commit\n' >> "${HOOK_LOG}"
SH
        chmod +x "${hooks}/pre-commit"
    fi
    extract_step "${recipe}" "${id}" "${kind}" > "${folder}/step.sh"
    test -s "${folder}/step.sh"
    (
        cd "${repo}"
        case "${mode}" in
            supplied|summary) message-agent supplied "${message}" ;;
            empty|missing) message-agent "${mode}" "${message}" ;;
            clean) message-agent missing "${message}" ;;
        esac
        [[ "${mode}" = clean ]] || printf 'correction\n' > fix.txt
        worktree_context="$(jq -nc --arg p "$(pwd -P)" '{worktree_path: $p}')"
        unset RECIPE_VAR_step_recovery_dir
        env RECIPE_VAR_worktree_setup="${worktree_context}" bash "${folder}/step.sh"
    ) > "${folder}/step.log" 2>&1 && status=0 || status=$?

    case "${mode}" in
        supplied|summary)
            if [[ "${status}" != 0 ]]; then
                cat "${folder}/step.log" >&2
                return 1
            fi
            test "$(git -C "${repo}" rev-list --count "${before}..HEAD")" = 1
            test "$(git -C "${repo}" log -1 --format=%B)" = "$(cat "${MESSAGE_INPUT}")"
            test "$(git -C "${repo}" diff-tree --no-commit-id --name-only -r HEAD)" = fix.txt
            test "$(git -C "${repo}" show HEAD:fix.txt)" = correction
            test "$(cat "${HOOK_LOG}")" = commit
            ;;
        empty|missing)
            test "${status}" != 0
            test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
            ;;
        clean)
            test "${status}" = 0
            test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
            ;;
    esac
    case "${id}" in
        checkpoint-*) ;;
        *) test "$(git -C "${folder}/origin.git" rev-parse refs/heads/task)" \
            = "$(git -C "${repo}" rev-parse HEAD)" ;;
    esac
    echo "PASS: ${recipe} ${mode}"
}

while read -r recipe id message kind; do
    for mode in supplied summary empty missing; do
        run_site_case "${recipe}" "${id}" "${message}" "${kind}" "${mode}"
    done
    # The example runs only after a fix; bash steps retain their clean path.
    if [[ "${kind}" = command ]]; then
        run_site_case "${recipe}" "${id}" "${message}" "${kind}" clean
    fi
done <<'SITES'
consensus-pr-feedback step12-push-updates consensus-feedback-commit-message command
workflow-tdd checkpoint-after-implementation workflow-implementation-commit-message command
workflow-refactor-review checkpoint-after-review-feedback workflow-review-checkpoint-commit-message command
workflow-pr-review step-18c-push-feedback-changes workflow-feedback-commit-message command
workflow-finalize step-20b-push-cleanup workflow-cleanup-commit-message command
workflow-publish step-16b-outside-in-fix-loop workflow-outside-in-commit-message example
SITES
