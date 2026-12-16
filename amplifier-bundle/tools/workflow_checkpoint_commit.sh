#!/usr/bin/env bash
# Workflow commit helpers; real pre-commit hooks remain authoritative.

# repo_hooks_install (#2626).
# shellcheck source=workflow_repo_hooks.sh
. "${BASH_SOURCE[0]%/*}/workflow_repo_hooks.sh" \
  || echo "WARNING: workflow_checkpoint_commit.sh: workflow_repo_hooks.sh did not load; a checkout without the repository's hooks is not given them before a checkpoint commit (#2626)." >&2

# Scoped checkpoint commit. A checkout that reached it without the
# repository's hooks gets them first, so the commit runs its pre-commit hook
# (#2626).
commit_with_pre_commit_guard() {
  local pre_commit_hook
  amplihack_prepare_git_commit_identity || return 1
  if declare -F repo_hooks_install >/dev/null; then repo_hooks_install; fi
  pre_commit_hook="$(git rev-parse --git-path hooks/pre-commit)"
  if [ -f "$pre_commit_hook" ] && [ ! -f .pre-commit-config.yaml ]; then
    PRE_COMMIT_ALLOW_NO_CONFIG=1 git commit "$@"
  elif git commit "$@"; then
    return 0
  else
    return "$?"
  fi
}

# with_commit_message_file <step> <name> <writer> <command...>
#
# Runs <command...> with the path of the agent-written commit message <name>
# appended (#3595); the recipes pass the guarded commit above and its `-F`
# option as <command...>. <writer> is the agent step that writes the message.
#
# - The file is <name> in this worktree's git directory, named by an absolute
#   path, so the writer and the committer reach the same file whatever their
#   working directories.
# - Once the command succeeds the file is removed, so a later commit never
#   reuses this message.
# - A missing or blank message does not end the step. The callers are bash
#   steps, where no agent is present to write it, and #3595 adds no check
#   that ends a run (#2809). The command commits under a fallback message
#   naming <step> and <writer> instead, and a `warning:` line on stderr, which
#   each step prints, names the file that was missing. The fallback is a
#   temporary file outside the worktree and is removed once the command ends,
#   so it never reaches a later commit either.
with_commit_message_file() {
  local step="$1" name="$2" writer="$3" file fallback rc=0
  shift 3
  file="$(git rev-parse --path-format=absolute --git-path "$name")" || return 1
  if grep -qs '[^[:space:]]' "$file"; then
    "$@" "$file" || rc=$?
    [ "$rc" -ne 0 ] || rm -f -- "$file"
    return "$rc"
  fi
  echo "warning: $step: no commit message at $file, where $writer writes a summary of the staged changes; committing under a fallback message that names this step, which may not meet the repository's commit-message rules" >&2
  fallback="$(mktemp -t workflow-fallback-commit-message-XXXXXX)" || return 1
  printf '%s\n\n%s\n' "Commit the changes staged at $step" \
    "$writer wrote no commit message, so $step used this fallback. It may not meet the repository's commit-message rules." >"$fallback"
  "$@" "$fallback" || rc=$?
  rm -f -- "$fallback"
  [ "$rc" -ne 0 ] || rm -f -- "$file"
  return "$rc"
}
