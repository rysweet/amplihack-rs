#!/usr/bin/env bash
# workflow_repo_hooks.sh: the repository's own pre-commit and pre-push hooks in
# a run's checkout (issue #2626).
#
# A run's clone or worktree started without the repository's hooks, so every
# commit and push before something later installed them ran no hook at all.
# These functions put the hooks in place where a run's checkout is made and
# before a recipe-owned commit, and stop a recipe-owned push when they are
# still missing.
#
#   repo_hooks_install [checkout]
#       Installs the repository's pre-commit and pre-push hooks when the
#       checkout has a .pre-commit-config.yaml and either hook is missing or
#       not executable. Always returns 0: a checkout that cannot get its hooks
#       is reported on stderr, and the push check below is what stops it.
#   repo_hooks_require_for_push [checkout]
#       Returns 1, after an ERROR on stderr naming each missing hook, the hooks
#       directory and what to do, when the checkout has a
#       .pre-commit-config.yaml and either hook is missing or not executable.
#       What to do is the install command, or, when core.hooksPath is set
#       (pre-commit install refuses to run then), the folder that must
#       provide the hook. REPO_HOOKS_MISSING holds the missing hook names and
#       REPO_HOOKS_ADVICE that advice on return.
#
# The hooks directory is `git rev-parse --git-path hooks`, which honours
# core.hooksPath and, in a linked worktree, is the clone's common one. Nothing
# here writes git configuration, sets SKIP or passes a hook-skipping flag, and
# nothing installs over a configured core.hooksPath. Messages go to stderr, so
# a recipe step's stdout stays free for its JSON.
#
# Sourced by workflow_hook_repair.sh and workflow_checkpoint_commit.sh, and
# runnable as `workflow_repo_hooks.sh install|require-for-push [checkout]`.

REPO_HOOKS_NAMES="pre-commit pre-push"
# --allow-missing-config: the hooks folder is shared by every worktree of a
# clone, and a worktree on a branch without the config must still push.
REPO_HOOKS_INSTALL_CMD="pre-commit install --allow-missing-config --hook-type pre-commit --hook-type pre-push"
REPO_HOOKS_TOOL_INSTALL_CMD="python3 -m pip install --user pre-commit"

# repo_hooks_state <checkout>: sets REPO_HOOKS_TOP, REPO_HOOKS_DIR and
# REPO_HOOKS_MISSING. Returns 1 when there is nothing to check: not a git
# work tree, or no .pre-commit-config.yaml.
repo_hooks_state() {
  local h
  REPO_HOOKS_TOP=""; REPO_HOOKS_DIR=""; REPO_HOOKS_MISSING=""
  REPO_HOOKS_TOP="$(git -C "${1:-.}" rev-parse --show-toplevel 2>/dev/null)" || return 1
  [ -n "$REPO_HOOKS_TOP" ] && [ -f "$REPO_HOOKS_TOP/.pre-commit-config.yaml" ] || return 1
  REPO_HOOKS_DIR="$(git -C "$REPO_HOOKS_TOP" rev-parse --path-format=absolute --git-path hooks 2>/dev/null)" || return 1
  for h in $REPO_HOOKS_NAMES; do
    [ -f "$REPO_HOOKS_DIR/$h" ] && [ -x "$REPO_HOOKS_DIR/$h" ] || REPO_HOOKS_MISSING="${REPO_HOOKS_MISSING:+$REPO_HOOKS_MISSING }$h"
  done
  return 0
}

repo_hooks_install() {
  local hooks_path out
  repo_hooks_state "${1:-.}" || return 0
  [ -n "$REPO_HOOKS_MISSING" ] || return 0
  hooks_path="$(git -C "$REPO_HOOKS_TOP" config --get core.hooksPath 2>/dev/null || true)"
  if [ -n "$hooks_path" ]; then
    echo "WARNING: the checkout ${REPO_HOOKS_TOP} has no executable ${REPO_HOOKS_MISSING} hook in ${REPO_HOOKS_DIR}. core.hooksPath is set to ${hooks_path}, so that path must provide them; nothing is installed over it (#2626)." >&2
    return 0
  fi
  if ! command -v pre-commit >/dev/null 2>&1; then
    echo "WARNING: the checkout ${REPO_HOOKS_TOP} has no executable ${REPO_HOOKS_MISSING} hook in ${REPO_HOOKS_DIR}, and the pre-commit tool is not on PATH, so git commit and git push there run none of the repository's hooks. Install the tool with '${REPO_HOOKS_TOOL_INSTALL_CMD}', then run '${REPO_HOOKS_INSTALL_CMD}' in the checkout (#2626)." >&2
    return 0
  fi
  if out="$(cd -- "$REPO_HOOKS_TOP" && pre-commit install --allow-missing-config --hook-type pre-commit --hook-type pre-push 2>&1)"; then
    echo "INFO: installed the repository's pre-commit and pre-push hooks in ${REPO_HOOKS_DIR} for ${REPO_HOOKS_TOP} (#2626)." >&2
  else
    echo "WARNING: '${REPO_HOOKS_INSTALL_CMD}' failed in ${REPO_HOOKS_TOP}, so the ${REPO_HOOKS_MISSING} hook is still missing (#2626). Its output follows." >&2
    printf '%s\n' "$out" >&2
  fi
  return 0
}

repo_hooks_require_for_push() {
  local h hooks_path
  REPO_HOOKS_ADVICE=""
  repo_hooks_state "${1:-.}" || { REPO_HOOKS_MISSING=""; return 0; }
  [ -n "$REPO_HOOKS_MISSING" ] || return 0
  hooks_path="$(git -C "$REPO_HOOKS_TOP" config --get core.hooksPath 2>/dev/null || true)"
  if [ -n "$hooks_path" ]; then
    REPO_HOOKS_ADVICE="core.hooksPath is set to ${hooks_path}, so the folder ${REPO_HOOKS_DIR} must provide the ${REPO_HOOKS_MISSING} hook; pre-commit install does not run while core.hooksPath is set."
  else
    REPO_HOOKS_ADVICE="Install the hooks in the checkout with '${REPO_HOOKS_INSTALL_CMD}', then push again."
  fi
  for h in $REPO_HOOKS_MISSING; do
    echo "ERROR: not pushing: the ${h} hook is missing or not executable in ${REPO_HOOKS_DIR}, so git push from ${REPO_HOOKS_TOP} would skip the repository's checks (#2626)." >&2
  done
  echo "  ${REPO_HOOKS_ADVICE}" >&2
  return 1
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  case "${1:-}" in
    install) shift; repo_hooks_install "$@" ;;
    require-for-push) shift; repo_hooks_require_for_push "$@" ;;
    *) echo "usage: $0 install|require-for-push [checkout]" >&2; exit 2 ;;
  esac
fi
