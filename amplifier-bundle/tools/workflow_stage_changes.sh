#!/usr/bin/env bash
# workflow_stage_changes.sh — stage_workflow_changes, the replacement for
# `git add -A` in the checkpoint and publish steps (issue #1671).
#
# Stages tracked modifications and deletions, then every untracked,
# non-ignored file except build and packaging artefacts: a path with a
# component node_modules or __pycache__, or a component ending in .egg-info,
# at any depth; a `target` directory at the top or one holding Cargo's
# CACHEDIR.TAG, at any depth (so source such as src/target/mod.rs is still
# staged); amplihack's own runtime state at the top: .claude/runtime/ and
# .amplihack/; and the private execution reports at the top: run/reports/.
# An agent run in the worktree (a hook-repair round) writes all three.
# Lockfiles (uv.lock, Cargo.lock, package-lock.json ...) are source and are
# staged. A tracked file under the two runtime directories is still staged
# when modified. Excluded paths are reported on stderr.
#
# run/reports/ differs from the runtime directories in one way (#2839): a
# report an earlier agent already staged, or one already tracked and since
# rewritten, is taken back out of the index after the add, so an already
# tracked report cannot publish fresh content in a product commit. That step
# is index-only — the bytes stay on disk — and a staged *deletion* passes
# through, so an ordinary commit removing previously published reports still
# works. Only the root directory is excluded: crates/foo/run/reports/x.json
# and run/reports.rs are source and are staged.
#
# Untracked paths are passed as literal pathspecs, so a file named `*` or
# `:(glob)x` is a name, not a pattern (SR-5). Writes nothing to stdout,
# installs no traps, and running it twice stages the same set.
#
# The TDD checkpoint stages a scoped path list of its own (#1672) rather than
# calling stage_workflow_changes, so it would miss the run/reports correction
# entirely. unstage_root_run_reports_here is that correction on its own, for a
# caller that has already staged.
#
# workflow_pull_merge is the counterpart a publishing step needs after its
# commit: the index correction above leaves a rewritten, tracked report on disk
# as an unstaged modification, and the pull that brings in a moved remote must
# keep it. It lives here because this module creates that state.
#
# Contract: docs/reference/recipe-commit-hook-repair.md#staging-rules

# workflow_stage_filter <top>: NUL-separated untracked paths (relative to
# <top>) on stdin, the ones that are not build artefacts, runtime state or
# private root run/reports content on stdout, NUL-separated. Skipped paths are
# reported on stderr. Also used by the TDD checkpoint, whose first add is
# scoped to the paths it captured (#1672).
workflow_stage_filter() {
  local top="${1-}" path rest prefix cargo_dir=""
  [ -n "$top" ] || { echo 'stage_workflow_changes: empty filter root' >&2; return 2; }
  # The checkpoint recipe supplies ".". Resolve it before checking tags,
  # while refusing empty or failed canonicalisation results.
  top="$(cd -- "$top" && pwd -P)" || return 2
  [[ "$top" == /* && "$top" != / && -d "$top" ]] \
    || { echo 'stage_workflow_changes: invalid canonical filter root' >&2; return 2; }
  # The artefact test is inline in this loop, not a per-path function call:
  # one call per untracked path was most of the cost on a large un-ignored node_modules or target tree.
  # The runtime directories and run/reports are matched at the top only: the
  # leading `/` of the subject anchors them, so crates/foo/run/reports/x.json
  # and run/reports.rs are still staged.
  while IFS= read -r -d '' path; do
    case "/${path}/" in
      */node_modules/*|*/__pycache__/*|*.egg-info/*|/.claude/runtime/*|/.amplihack/*|/run/reports/*|/target/*)
        printf 'stage_workflow_changes: skipped %s\n' "$path" >&2; continue ;;
      */target/*)
        # The last Cargo directory found is remembered, so a large build tree
        # costs one test per file, not one per directory level.
        if [ -n "$cargo_dir" ] && [ "${path#"$cargo_dir"/}" != "$path" ]; then
          printf 'stage_workflow_changes: skipped %s\n' "$path" >&2; continue
        fi
        rest="$path"; prefix=""
        while :; do
          case "$rest" in */*) ;; *) break ;; esac
          prefix="${prefix:+${prefix}/}${rest%%/*}"; rest="${rest#*/}"
          case "/${prefix}" in
            */target) [ -f "${top}/${prefix}/CACHEDIR.TAG" ] && { cargo_dir="$prefix"; break; } ;;
          esac
        done
        if [ -n "$cargo_dir" ] && [ "${path#"$cargo_dir"/}" != "$path" ]; then
          printf 'stage_workflow_changes: skipped %s\n' "$path" >&2; continue
        fi ;;
    esac
    printf '%s\0' "$path"
  done
}

# unstage_root_run_reports <top> <scratch>: take the private execution reports
# at the top of the worktree back out of the index (#2839). A path added by an
# earlier agent is dropped; one already tracked and since rewritten is reverted
# to its committed blob, so an already tracked report cannot publish fresh
# content in a product commit. A staged deletion passes through untouched,
# which is what an ordinary report-cleanup commit needs. Index-only: the files
# keep their bytes on disk. Each affected path is reported on stderr.
unstage_root_run_reports() {
  local top="${1-}" scratch="${2-}" list path help born=0 rc=0
  [ -n "$top" ] && [ -n "$scratch" ] || { echo 'stage_workflow_changes: unstage called without a root or scratch' >&2; return 2; }
  list="${scratch:?}/reports"
  git -C "$top" rev-parse --verify -q HEAD >/dev/null 2>&1 && born=1
  # `run/reports` is a plain relative pathspec issued with -C <top>, so it is
  # root-anchored, and matched at component boundaries: run/reports.rs is not
  # a report. --literal-pathspecs keeps a report named `*` a name (SR-5).
  if [ "$born" = 1 ]; then
    # --no-renames so a move into or inside the directory cannot hide the
    # destination inside a single R row; the lowercase `d` excludes staged
    # deletions and keeps A, M and T.
    git -C "$top" --literal-pathspecs diff --cached --name-only -z --no-renames \
      --diff-filter=d -- run/reports >"$list" || return $?
  else
    # Nothing is committed yet, so every cached report path is an addition.
    git -C "$top" --literal-pathspecs ls-files --cached -z -- run/reports >"$list" || return $?
  fi
  [ -s "$list" ] || return 0
  while IFS= read -r -d '' path; do
    printf 'stage_workflow_changes: unstaged %s\n' "$path" >&2
  done <"$list"
  if [ "$born" = 1 ]; then
    # `git reset -h` exits 129, so its text is tested with case, not a pipe.
    help="$(git reset -h 2>&1)" || true
    case "$help" in
      *--pathspec-from-file*)
        git -C "$top" --literal-pathspecs reset -q --pathspec-from-file="$list" --pathspec-file-nul HEAD >&2 || rc=$? ;;
      # git older than 2.26 has no --pathspec-from-file on reset.
      *) xargs -0 git -C "$top" --literal-pathspecs reset -q HEAD -- <"$list" >&2 || rc=$? ;;
    esac
  else
    # With no HEAD there is no blob to revert to; drop the entry instead.
    help="$(git rm -h 2>&1)" || true
    case "$help" in
      *--pathspec-from-file*)
        git -C "$top" --literal-pathspecs rm --cached --quiet --force --ignore-unmatch \
          --pathspec-from-file="$list" --pathspec-file-nul >&2 || rc=$? ;;
      *) xargs -0 git -C "$top" --literal-pathspecs rm --cached --quiet --force --ignore-unmatch -- <"$list" >&2 || rc=$? ;;
    esac
  fi
  return "$rc"
}

# workflow_report_moved_files <top> <scratch>: a file moved into run/reports/
# leaves only its staged deletion behind, so say where it went (#2855). Only an
# identical copy is recognised. Reporting only: it never fails the staging.
workflow_report_moved_files() {
  local top="${1:?}" scratch="${2:?}" meta path dest id old empty
  git -C "$top" diff --cached --raw --no-abbrev --no-renames --diff-filter=D -z >"${scratch}/deleted" 2>/dev/null || return 0
  [ -s "${scratch}/deleted" ] || return 0
  git -C "$top" --literal-pathspecs ls-files --others -z -- run/reports >"${scratch}/untracked" 2>/dev/null || return 0
  empty="$(git -C "$top" hash-object --stdin </dev/null)" || return 0
  while IFS= read -r -d '' dest <&3; do
    [ -f "${top}/${dest}" ] && [ ! -L "${top}/${dest}" ] || continue
    id="$(git -C "$top" hash-object -- "$dest" 2>/dev/null)" || continue
    [ "$id" != "$empty" ] || continue
    while IFS= read -r -d '' meta && IFS= read -r -d '' path; do
      read -r _ _ old _ <<<"$meta"
      case "$path" in run/reports/*) continue ;; esac
      [ "$old" != "$id" ] \
        || printf 'stage_workflow_changes: %s was moved to %s: its deletion is staged, the new copy is not committed\n' "$path" "$dest" >&2
    done <"${scratch}/deleted"
  done 3<"${scratch}/untracked"
  return 0
}

# workflow_stage_scratch: allocate and print one private, owned scratch
# directory inside this repository's Git metadata -- never inside the tree
# being staged. The caller removes it. A failed or malformed allocation is
# refused with status 2 and is never consumed or cleaned up (#1937). Both
# entry points below allocate through this, so there is one boundary to audit.
workflow_stage_scratch() {
  local git_dir scratch physical
  git_dir="$(git rev-parse --absolute-git-dir)" || return $?
  case "$git_dir" in /*) ;; *) echo 'stage_workflow_changes: empty or relative Git metadata path' >&2; return 2 ;; esac
  git_dir="$(cd -- "$git_dir" && pwd -P)" || return 2
  [[ "$git_dir" == /* && "$git_dir" != / && -d "$git_dir" ]] \
    || { echo 'stage_workflow_changes: invalid canonical repository paths' >&2; return 2; }
  scratch="$(umask 077 && mktemp -d "${git_dir:?}/stage-workflow-changes.XXXXXX")" || return $?
  case "$scratch" in "${git_dir:?}/stage-workflow-changes."*) ;; *) echo 'stage_workflow_changes: invalid scratch allocation' >&2; return 2 ;; esac
  [[ -d "$scratch" && ! -L "$scratch" && -O "$scratch" ]] || { echo 'stage_workflow_changes: scratch is not an owned directory' >&2; return 2; }
  physical="$(cd -- "$scratch" && pwd -P)" || return 2
  [[ -n "$physical" && "$physical" == "$scratch" && "${scratch%/*}" == "$git_dir" ]] \
    || { echo 'stage_workflow_changes: scratch escaped Git metadata' >&2; return 2; }
  printf '%s' "$scratch"
}

# unstage_root_run_reports_here: unstage_root_run_reports for the worktree the
# caller is standing in, allocating and removing a scratch of its own. The TDD
# checkpoint stages the scoped path list of #1672 instead of calling
# stage_workflow_changes -- that list is built from `git diff --name-only` plus
# untracked paths, so its filter never sees a report that is already staged or
# already tracked -- and so needs this correction (#2839) without the rest of
# the helper, and has no scratch to lend it.
unstage_root_run_reports_here() {
  local top scratch rc=0
  top="$(git rev-parse --show-toplevel)" || return $?
  case "$top" in /*) ;; *) echo 'stage_workflow_changes: empty or relative worktree path' >&2; return 2 ;; esac
  top="$(cd -- "$top" && pwd -P)" || return 2
  [[ "$top" == /* && "$top" != / && -d "$top" ]] \
    || { echo 'stage_workflow_changes: invalid canonical repository paths' >&2; return 2; }
  scratch="$(workflow_stage_scratch)" || return $?
  unstage_root_run_reports "$top" "$scratch" || rc=$?
  workflow_report_moved_files "$top" "$scratch"
  rm -rf -- "${scratch:?}"
  return "$rc"
}

# workflow_pull_merge [git-option...]: bring a moved remote branch into the
# local one with a plain merge, never a rebase (#2994). A rebase rewrites the
# branch's published history and, on a conflict, leaves HEAD detached, which
# every later step and push-failure-recovery treat as unsafe.
#
# Fetches only the configured upstream branch and merges it once.
# Runs `git pull --no-tags --no-rebase --ff --no-edit REMOTE REF`. --no-rebase overrides
# pull.rebase and --ff overrides pull.ff=only, which some gits apply to a
# diverged branch even with --no-rebase, so the result is a fast-forward or a
# merge commit whatever the user's configuration. merge.autoStash keeps the one
# unstaged change the corrections above leave behind (#2839): a run/reports
# file the repository tracks and the run has rewritten. The stash lives in
# MERGE_AUTOSTASH, not on refs/stash (shared with every other worktree), and
# is reapplied with its bytes intact. If the remote also changed that file,
# git's own autostash rules apply and git reports the result.
#
# If the pull fails part-way through a merge it started (a conflict), the
# merge is aborted, which also restores the autostash, so the caller is left
# on its branch with no MERGE_HEAD: the state push-failure-recovery accepts,
# and whose agent repeats the merge itself and sees git's message first-hand.
# A merge already in progress before the call (an agent's own attempt, say)
# makes git refuse the pull, and is left exactly as it was found.
#
# The arguments sit in git's global-option position, so callers pass only
# literal options such as --no-pager. git's output goes to stderr, where each
# caller shows it; the function writes nothing of its own unless the abort
# itself fails. Returns the pull's exit status.
workflow_pull_merge() {
  local rc=0 merging_before=false branch remote ref
  branch="$(git "$@" symbolic-ref -q --short HEAD || true)"
  remote="$(git "$@" config --get "branch.$branch.remote" || true)"
  ref="$(git "$@" config --get "branch.$branch.merge" || true)"
  git "$@" rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1 && merging_before=true
  git -c merge.autoStash=true "$@" pull --no-tags --no-rebase --ff --no-edit "$remote" "$ref" >&2 || rc=$?
  if [ "$rc" -ne 0 ] && [ "$merging_before" = false ] \
    && git "$@" rev-parse -q --verify MERGE_HEAD >/dev/null 2>&1; then
    git "$@" merge --abort >&2 \
      || echo "workflow_pull_merge: git merge --abort failed (exit $?); the merge is still in progress" >&2
  fi
  return "$rc"
}

stage_workflow_changes() {
  local top scratch list add_help rc=0
  top="$(git rev-parse --show-toplevel)" || return $?
  case "$top" in /*) ;; *) echo 'stage_workflow_changes: empty or relative worktree path' >&2; return 2 ;; esac
  top="$(cd -- "$top" && pwd -P)" || return 2
  [[ "$top" == /* && "$top" != / && -d "$top" ]] \
    || { echo 'stage_workflow_changes: invalid canonical repository paths' >&2; return 2; }
  # Keep both lists in one private allocation, never in the tree being staged.
  # Do not consume or clean up a failed/invalid allocator result.
  scratch="$(workflow_stage_scratch)" || return $?
  list="${scratch:?}/paths"
  # No pathspec: `add -u` covers the whole tree, and unlike `-- :/` it does
  # not fail in a repository with nothing tracked yet.
  git -C "$top" add -u || { rc=$?; rm -rf -- "${scratch:?}"; return "$rc"; }
  # --full-name with `:/` lists paths from the top whatever the cwd.
  git -C "$top" ls-files --others --exclude-standard --full-name -z -- :/ >"${list}.all" || {
    rc=$?
    rm -rf -- "${scratch:?}"
    return "$rc"
  }
  workflow_stage_filter "$top" <"${list}.all" >"$list" || {
    rc=$?; rm -rf -- "${scratch:?}"; return "$rc"
  }
  if [ -s "$list" ]; then
    # `git add -h` exits 129, so its text is tested with case, not a pipe:
    # under pipefail the pipe would always be false.
    add_help="$(git add -h 2>&1)" || true
    case "$add_help" in
      *--pathspec-from-file*)
        git -C "$top" --literal-pathspecs add --pathspec-from-file="$list" --pathspec-file-nul >&2 || rc=$? ;;
      # git older than 2.25 has no --pathspec-from-file.
      *) xargs -0 git -C "$top" --literal-pathspecs add -- <"$list" >&2 || rc=$? ;;
    esac
  fi
  # Last, so that both the `add -u` above and anything an earlier agent staged
  # are covered, and so that running the helper twice leaves the same index.
  unstage_root_run_reports "$top" "$scratch" || rc=$?
  workflow_report_moved_files "$top" "$scratch"
  rm -rf -- "${scratch:?}"
  return "$rc"
}
