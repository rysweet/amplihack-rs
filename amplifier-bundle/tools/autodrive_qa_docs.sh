#!/usr/bin/env bash
# autodrive_qa_docs.sh — is this pull request documentation and nothing else?
# (issue #2219.) autodrive_qa_scope.sh loads this file from its own physical
# directory and from nowhere else: never $PWD, REPO_PATH or the pull
# request's tree. It is a gate file (GATE_FILES in merge_guard.rs), because
# the merge gate's gadugi decision passes through it.
#
# It lives beside autodrive_qa_scope.sh rather than inside it because that
# file is at its 400-line brick budget (test-issue-1516-qa-command-selection.sh,
# "static constraints"), the same reason autodrive_qa_sources.sh is its own
# file. The split is physical only: this file reads _AD_PATHS and
# _AD_PATHS_STATE from the scan autodrive_qa_scope.sh already made, in the
# same shell, so it runs no git command of its own.
#
#   autodrive_qa_docs_only <dir>  ->  true | false | unknown
#
# This file only DEFINES a function and runs nothing it reads: no eval, no
# shell on built text, and a changed path is only ever compared with `case`
# and parameter expansion, never executed. LC_ALL=C; bash 3.2+ and tr.
# Contract: docs/reference/auto-drive-qa.md, "Documentation-only measurement",
# which lists each rule.

# autodrive_qa_docs_only <dir> -> true, false or unknown: `true` only when the
# changed-path list is KNOWN and NON-EMPTY and every path is inert
# documentation. An unread list is `unknown`, which keeps gadugi required.
autodrive_qa_docs_only() {
  local -x LC_ALL=C
  local p="" l=""
  _autodrive_qa_scan "${1:-.}"
  # A `known` list holding nothing is the `empty` answer, not the `unknown`
  # one: the list was read and it named no documentation. _autodrive_qa_scan
  # makes `known` imply non-empty today, so the guard is unreachable; it is
  # here because its absence does not fail the same way twice — bash 5 walks
  # out of the loop and exempts the whole pull request, bash 3.2 stops on an
  # unbound variable — and the production shell is the one that fails open.
  case "$_AD_PATHS_STATE" in
    known) [ -n "${_AD_PATHS[0]+x}" ] || { printf 'false\n'; return 0; } ;;
    empty) printf 'false\n'; return 0 ;;
    *) printf 'unknown\n'; return 0 ;;
  esac
  # The byte-exact rule first, because it needs no lowercased copy and so
  # costs no process. Either rule failing on any path gives `false`, so which
  # of the two sees a path first cannot change the answer.
  for p in "${_AD_PATHS[@]}"; do
    case "$p" in
      LICENSE | NOTICE | COPYING) ;;
      # Prose extensions only where prose lives (#2267): under `docs/`, at the
      # repository root, or as a README or CHANGELOG. Elsewhere a prompt, a
      # template or a fixture wears them too.
      docs/*.md | */docs/*.md | docs/*.markdown | */docs/*.markdown | docs/*.rst | */docs/*.rst) ;;
      */README.md | */README.markdown | */README.rst | */CHANGELOG.md | */CHANGELOG.markdown | */CHANGELOG.rst) ;;
      */*.md | */*.markdown | */*.rst) printf 'false\n'; return 0 ;;
      *.md | *.markdown | *.rst) ;;
      # `.txt` only where prose lives. `*` spans `/` in a case pattern, so the
      # first arm is any depth under a `docs/` component, at the root or below
      # one; the second is the root documentation names, byte-exact like
      # LICENSE above. Everything else ending `.txt` falls through to `false`.
      docs/*.txt | */docs/*.txt) ;;
      README.txt | CHANGELOG.txt | CHANGES.txt | LICENSE.txt | NOTICE.txt \
        | COPYING.txt | AUTHORS.txt | CONTRIBUTING.txt | INSTALL.txt) ;;
      *) printf 'false\n'; return 0 ;;
    esac
  done
  # Now the case-insensitive rules, against a lowercased copy of the list
  # carrying a leading `/` per path, so that a directory rule and a root
  # basename (`/agents.md`) match the same `*/name` pattern. ONE `tr` for the
  # whole list rather than one per path: a fork costs milliseconds and a
  # large pull request has hundreds of paths. Safe because a changed path
  # holding a newline already emptied _AD_PATHS in _autodrive_qa_changed_raw,
  # so no path spans two lines here. A here-string, never a pipe, so that
  # `return` below returns from this function.
  while IFS= read -r l; do
    case "/$l" in
      */.*/* | */amplifier-bundle/* \
        | */agents.md | */claude.md | */skill.md \
        | *requirements*.txt | *constraints*.txt | */cmakelists.txt) printf 'false\n'; return 0 ;;
    esac
  done <<< "$(printf '%s\n' "${_AD_PATHS[@]}" | tr 'A-Z' 'a-z')"
  printf 'true\n'
}
