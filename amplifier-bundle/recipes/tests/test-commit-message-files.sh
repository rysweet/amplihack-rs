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
export ROOT AGENT_ELSEWHERE="${WORK}/elsewhere"
mkdir -p "${AGENT_ELSEWHERE}"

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
# The real hook check: the crusty block runs it from the launch tools before
# its push, and a missing helper fails the push (#2626).
cp -- "${ROOT}/amplifier-bundle/tools/workflow_repo_hooks.sh" "${ROOT}/amplifier-bundle/tools/git-identity.sh" "${WORK}/tools/"
chmod +x "${WORK}/tools/autodrive_worktree_guard.sh" "${WORK}/bin/amplihack"
export PATH="${WORK}/bin:${PATH}"

# The stand-in reads repository instructions and writes the supplied message.
# Message authorship is separate from the recipe's actual commit command.
# It expands the path exactly as the recipe prompt spells it, from a
# subdirectory, and then writes from a directory outside the repository, so
# a path that depends on the working directory misses the commit's file.
cat > "${WORK}/bin/message-agent" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
mode="$1" name="$2" prompt_recipe="$3"
cat AGENTS.md CONTRIBUTING.md >/dev/null
expressions="$(grep -oE '`\$\(git [^`]*--git-path '"${name}"'\)`' \
    "${ROOT}/amplifier-bundle/recipes/${prompt_recipe}.yaml" | LC_ALL=C sort -u)"
test -n "${expressions}"
test "$(printf '%s\n' "${expressions}" | wc -l)" -eq 1
expression="${expressions#\`\$(}"
expression="${expression%)\`}"
read -r -a command <<< "${expression}"
test "${command[0]}" = git
mkdir -p notes
message_file="$(cd notes && "${command[@]}")"
case "${message_file}" in
    /*) ;;
    *) echo "message path depends on the working directory: ${message_file}" >&2; exit 3 ;;
esac
cd "${AGENT_ELSEWHERE}"
case "${mode}" in
    supplied) cat "${MESSAGE_INPUT}" > "${message_file}" ;;
    empty) : > "${message_file}" ;;
    missing) rm -f -- "${message_file}" ;;
    skip) ;;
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
run_correction() {
    local agent_mode="$1" content="$2"
    (
        cd "${repo}"
        message-agent "${agent_mode}" autodrive-crusty-commit-message autodrive-crusty-round
        printf '%s\n' "${content}" > fix.txt
        # Used by the extracted recipe command.
        # shellcheck disable=SC2034
        fix_paths=(fix.txt)
        # shellcheck source=/dev/null
        . "${WORK}/${name}/correction.sh"
    ) > "${WORK}/${name}/step.log" 2>&1
}

run_case() {
    local name="$1" mode="$2" trailer="$3" repo hooks before status message_path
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
    message_path="$(git -C "${repo}" rev-parse --path-format=absolute --git-path autodrive-crusty-commit-message)"

    if [[ "${mode}" = stale ]]; then
        # A first correction commits and consumes its message. A second
        # correction whose message was never written must stop, naming the
        # file, rather than commit under the first correction's message.
        if ! run_correction supplied 'earlier correction'; then
            cat "${WORK}/${name}/step.log" >&2
            return 1
        fi
        test "$(git -C "${repo}" rev-list --count "${before}..HEAD")" = 1
        test ! -e "${message_path}"
        before="$(git -C "${repo}" rev-parse HEAD)"
        run_correction skip correction && status=0 || status=$?
    else
        run_correction "${mode}" correction && status=0 || status=$?
    fi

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
        test ! -e "${message_path}"
    else
        test "${status}" != 0
        test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
        # The example relies on git's own reason, then names the message file.
        if [[ "${mode}" = empty ]]; then
            grep -qF 'empty commit message' "${WORK}/${name}/step.log"
        else
            grep -qF "could not read log file '${message_path}'" "${WORK}/${name}/step.log"
        fi
        grep -qF 'STOP: the commit failed; read git' "${WORK}/${name}/step.log"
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
run_case stale stale none

# A launch side without git-identity.sh stops the step, and the copy that the
# pull request's worktree holds does not run (#1590).
hostile="${WORK}/hostile/repo"
mkdir -p "${hostile}/amplifier-bundle/tools" "${WORK}/hostile/tools"
cp -- "${WORK}/tools/autodrive_worktree_guard.sh" "${WORK}/hostile/tools/"
printf 'touch "%s"\n' "${WORK}/hostile/ran" > "${hostile}/amplifier-bundle/tools/git-identity.sh"
sed -e "s|{{repo_path}}|${hostile}|g" \
    -e "s|{{autodrive_launch_tools}}|${WORK}/hostile/tools|g" \
    -e 's|{{pr_number}}|7|g' "${WORK}/correction.template" > "${WORK}/hostile/correction.sh"
# shellcheck source=/dev/null
if (export REPO_PATH="${hostile}"; fix_paths=(fix.txt); . "${WORK}/hostile/correction.sh") >/dev/null 2>&1; then
    echo "FAIL: the step went on without git-identity.sh in the launch tools" >&2
    exit 1
fi
test ! -e "${WORK}/hostile/ran"
echo "PASS: the worktree's git-identity.sh does not run"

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

run_site_step() {
    local agent_mode="$1" content="$2"
    (
        cd "${repo}"
        message-agent "${agent_mode}" "${message}" "${prompt_recipe}"
        [[ -z "${content}" ]] || printf '%s\n' "${content}" > fix.txt
        worktree_context="$(jq -nc --arg p "$(pwd -P)" '{worktree_path: $p}')"
        unset RECIPE_VAR_step_recovery_dir
        mkdir -p "${folder}/tmp"
        export TMPDIR="${folder}/tmp"
        env RECIPE_VAR_worktree_setup="${worktree_context}" bash "${folder}/step.sh"
    ) > "${folder}/step.log" 2>&1
}

run_site_case() {
    local recipe="$1" id="$2" message="$3" kind="$4" prompt_recipe="$5" mode="$6"
    local folder repo before status hooks message_path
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
    message_path="$(git -C "${repo}" rev-parse --path-format=absolute --git-path "${message}")"
    if [[ "${mode}" != clean && "${mode}" != unused ]]; then
        hooks="$(git -C "${folder}/main" rev-parse --absolute-git-dir)/hooks"
        cat > "${hooks}/pre-commit" <<'SH'
#!/usr/bin/env bash
printf 'commit\n' >> "${HOOK_LOG}"
SH
        chmod +x "${hooks}/pre-commit"
    fi
    extract_step "${recipe}" "${id}" "${kind}" > "${folder}/step.sh"
    test -s "${folder}/step.sh"
    case "${mode}" in
        supplied|summary) run_site_step supplied correction && status=0 || status=$? ;;
        empty|missing) run_site_step "${mode}" correction && status=0 || status=$? ;;
        stale)
            # The first commit consumes its message; a second commit whose
            # message was never written must not reuse it.
            if ! run_site_step supplied 'earlier correction'; then
                cat "${folder}/step.log" >&2
                return 1
            fi
            test "$(git -C "${repo}" rev-list --count "${before}..HEAD")" = 1
            test ! -e "${message_path}"
            before="$(git -C "${repo}" rev-parse HEAD)"
            run_site_step skip correction && status=0 || status=$?
            ;;
        clean) run_site_step missing '' && status=0 || status=$? ;;
        unused) run_site_step supplied '' && status=0 || status=$? ;;
    esac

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
            test ! -e "${message_path}"
            ;;
        empty|missing|stale)
            if [[ "${kind}" = command ]]; then
                # A bash step has no agent to write a forgotten message and
                # adds no check that ends a run (#2809). It commits under a
                # fallback message naming the step, through the hooks, and
                # its output names the missing file. The earlier message is
                # not reused and nothing is left for a later commit.
                if [[ "${status}" != 0 ]]; then
                    cat "${folder}/step.log" >&2
                    return 1
                fi
                test "$(git -C "${repo}" rev-list --count "${before}..HEAD")" = 1
                git -C "${repo}" log -1 --format=%B | grep -qF "${id}"
                if git -C "${repo}" log -1 --format=%B | grep -qF "$(head -n 1 "${MESSAGE_INPUT}")"; then
                    return 1
                fi
                test "$(git -C "${repo}" diff-tree --no-commit-id --name-only -r HEAD)" = fix.txt
                test "$(git -C "${repo}" show HEAD:fix.txt)" = correction
                grep -qF "${message_path}" "${folder}/step.log"
                if grep -qF 'rejected by hook' "${folder}/step.log"; then return 1; fi
                if [[ "${mode}" = stale ]]; then
                    test "$(cat "${HOOK_LOG}")" = "$(printf 'commit\ncommit')"
                else
                    test "$(cat "${HOOK_LOG}")" = commit
                fi
                test ! -e "${message_path}"
                test -z "$(find "${folder}/tmp" -type f -print)"
            elif [[ "${mode}" = empty ]]; then
                test "${status}" != 0
                test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
                grep -qF 'empty commit message' "${folder}/step.log"
            else
                test "${status}" != 0
                test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
                grep -qF "could not read log file '${message_path}'" "${folder}/step.log"
            fi
            ;;
        clean|unused)
            if [[ "${status}" != 0 ]]; then
                cat "${folder}/step.log" >&2
                return 1
            fi
            test "$(git -C "${repo}" rev-parse HEAD)" = "${before}"
            test ! -e "${message_path}"
            ;;
    esac
    case "${id}" in
        checkpoint-*) ;;
        *) test "$(git -C "${folder}/origin.git" rev-parse refs/heads/task)" \
            = "$(git -C "${repo}" rev-parse HEAD)" ;;
    esac
    echo "PASS: ${recipe} ${mode}"
}

while read -r recipe id message kind prompt_recipe; do
    for mode in supplied summary empty missing stale; do
        run_site_case "${recipe}" "${id}" "${message}" "${kind}" "${prompt_recipe}" "${mode}"
    done
    # The example runs only after a fix. A bash step with nothing staged
    # succeeds without a message and removes one it did not use.
    if [[ "${kind}" = command ]]; then
        run_site_case "${recipe}" "${id}" "${message}" "${kind}" "${prompt_recipe}" clean
        run_site_case "${recipe}" "${id}" "${message}" "${kind}" "${prompt_recipe}" unused
    fi
done <<'SITES'
consensus-pr-feedback step12-push-updates consensus-feedback-commit-message command consensus-pr-review
workflow-tdd checkpoint-after-implementation workflow-implementation-commit-message command workflow-tdd
workflow-refactor-review checkpoint-after-review-feedback workflow-review-checkpoint-commit-message command workflow-refactor-review
workflow-pr-review step-18c-push-feedback-changes workflow-feedback-commit-message command workflow-pr-review
workflow-finalize step-20b-push-cleanup workflow-cleanup-commit-message command workflow-finalize
workflow-publish step-16b-outside-in-fix-loop workflow-outside-in-commit-message example workflow-publish
SITES
