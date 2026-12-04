#!/usr/bin/env bash
# Workflow commit helpers; real pre-commit hooks remain authoritative.

# Scoped checkpoint commit.
commit_with_pre_commit_guard() {
  local pre_commit_hook
  amplihack_prepare_git_commit_identity || return 1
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
# - Once the command succeeds the file is removed. A later commit whose
#   message was never written then stops here instead of reusing this one.
# - A missing or blank message stops before git runs. The reason, naming the
#   file and its writer, is a `fatal:` line, so hook_repair_run reads it as a
#   failure of the commit itself and never as a hook's rejection.
with_commit_message_file() {
  local step="$1" name="$2" writer="$3" file rc
  shift 3
  file="$(git rev-parse --path-format=absolute --git-path "$name")" || return 1
  if ! grep -qs '[^[:space:]]' "$file"; then
    echo "fatal: $step: no commit message at $file; $writer writes a summary of the staged changes there, and each commit removes the message it used, so an earlier message is never reused" >&2
    return 128
  fi
  if "$@" "$file"; then
    rm -f -- "$file"
    return 0
  else
    rc=$?
    return "$rc"
  fi
}
