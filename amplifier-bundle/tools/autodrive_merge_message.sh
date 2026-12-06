#!/usr/bin/env bash
# autodrive_merge_message.sh — the commit message for an auto-drive merge.
#
# `main` squashes with `squash_merge_commit_message: COMMIT_MESSAGES`, so a
# merge that supplies no message gets every commit on the branch concatenated
# into one. That drags in each commit's trailers, a `Fixes #N` or `Task:` line
# written for a branch this one is stacked on, and anything else that was only
# ever true of a single commit. A wrong trailer on a pushed commit cannot be
# corrected afterwards: correcting it needs a force-push, and this workflow
# does not rewrite pushed commits. So the merge supplies the message itself,
# from the pull request's title and the description part of its body, without
# the merge-ready report; what GitHub adds to it is not seen here (issue #2056).
#
# A merge commit (`--merge`, #1888) takes the same composed subject and body.
# Given neither, GitHub writes the merge commit from the repository's
# `merge_commit_title` and `merge_commit_message` settings, and under
# `PR_BODY` the body is the whole pull request body, the merge-ready report
# included. Given these, the subject becomes the merge commit's headline and
# the body its message, as for a squash. A rebase writes no commit of its own
# and takes nothing.
#
# The caller is autodrive_merge, the merge request made by autodrive-finalize's
# `merge` step (#2575; #2819 left finalisation one agent step). It sources this
# file from the trusted launch bundle, never from the pull request's tree, in
# the same shell call that merges. This file only DEFINES functions; sourcing
# it has no side effects. It reads nothing a pull request could write except
# the `gh pr view` JSON it is handed. It also reads the operator's file of
# private terms (#3678). It runs no command that could merge.
#
# The body reaches `gh` on standard input, from the caller's own memory: the
# merge argv ends `--body-file -`, and the caller pipes MERGE_BODY into it. It
# is never handed over as a path. A file in the state directory can be
# rewritten by a process running as this same user (#1517 D5) between any
# check on it and `gh` opening it, and no check made by path can close that
# window (CWE-367). Bytes held in a shell variable are not reachable that way.
#
# One function here DOES write: autodrive_merge_record writes a copy of the
# body as the record of what a run commits. That file is never read back, so
# rewriting it changes the record and nothing else. It is still written
# privately, because it is the pull request's text at a deterministic name:
# see that function. It chooses no path and emits no blocker; the caller owns
# where state lives and what refusal means.

# autodrive_merge_sha12 <head-sha>: the head SHA's first 12 characters,
# printed only when they are 12 lowercase hex digits.
#
# The caller builds the record's file name from this, so a value that is not a
# SHA must never become a path: `..` would leave the private state directory.
# A head SHA reported by an agent or a platform read is not checked to that
# strength anywhere else.
autodrive_merge_sha12() {
  local sha12="${1:0:12}"
  [ "${#sha12}" -eq 12 ] || return 1
  case "$sha12" in *[!0123456789abcdef]*) return 1 ;; esac
  printf '%s' "$sha12"
}

# autodrive_merge_subject <pr-view-json> <pr>: the squash commit subject,
# `<title> (#N)`. Returns non-zero — which the caller turns into a blocker —
# when the title is absent, JSON null, not a string, blank once control
# characters are removed, or longer than 1024 characters.
#
# Read with jq, NEVER with the `orch helper` field reader. That resolves to
# `extract-json --require-field`, which deliberately selects the LAST JSON
# object carrying the field (#1337, PR #1347). A pull request body is free
# text and in this repository routinely quotes recipe and evidence JSON, so
# that helper is exactly the wrong reader for this input. jq parses the one
# object `gh` returned and nothing quoted inside it. Choosing jq here is a
# security control, not a style.
#
# The 1024-character bound, as `${#subject}` counts them, is a sanity bound
# well above GitHub's own 256-character title limit: anything past it is a
# read gone wrong, not a subject.
#
# Control characters are removed rather than only CR and LF: C0 (U+0000-001F),
# DEL (U+007F) and C1 (U+0080-009F). The subject reaches an operator's
# terminal through the caller's own messages and is written into the evidence
# bundle, so ESC, or the one-character C1 introducer CSI (U+009B), is an escape
# sequence delivered to a terminal, and NUL silently truncates a bash array
# element. Removing them is what stops a title forging a line of that bundle.
# They are removed by code point, in jq, not by byte with `tr`: as bytes, CSI
# is C2 9B, which `tr -d '\000-\037\177'` keeps, and deleting bytes 80-9F
# instead would cut characters such as U+039B (CE 9B) in half (crusty round 7).
#
# The ` (#N)` suffix is GitHub's own convention. It is what the platform would
# have produced for a pull request with two or more commits, and NOT for one
# with a single commit: `squash_merge_commit_title` is COMMIT_OR_PR_TITLE, which
# takes that commit's subject when there is only one (#1934 landed under its
# commit's subject, not its title). The merge always uses the title, so a
# one-commit pull request now lands under its title (crusty round 8). A title
# already ending with exactly this pull request's suffix keeps it, so the
# suffix is never doubled; a title ending with ANOTHER pull request's number
# still gets its own.
autodrive_merge_subject() {
  local json="${1:-}" pr="${2:-}" subject
  subject="$(printf '%s' "$json" | jq -r '
    if (has("title") and (.title | type == "string"))
    then [.title | explode[] | select(. > 31 and (. < 127 or . > 159))] | implode
    else error end' 2>/dev/null)" \
    || return 1
  [ "${#subject}" -le 1024 ] || return 1
  case "$subject" in
    *[![:space:]]*) ;;
    *) return 1 ;;
  esac
  case "$subject" in
    *" (#${pr})") printf '%s' "$subject" ;;
    *) printf '%s (#%s)' "$subject" "$pr" ;;
  esac
}

# autodrive_merge_body <pr-view-json>: set MERGE_BODY to the pull request's
# description: the body up to the merge-ready report, with NUL removed, and
# MERGE_REPORT_CUT to `yes` when a report was cut off, `no` otherwise. 0 — set.
# 1 — the body is unreadable, and MERGE_BODY is left empty.
#
# It sets variables rather than printing, because the caller would have to
# capture what it printed with `$(...)`, which strips every trailing newline.
#
# An absent `body` key is NOT an empty body: it is a read that came back
# malformed, and a criterion the caller cannot read never merges. JSON null IS
# an empty body — that is how `gh` reports a pull request with no description.
#
# The 65,536-byte bound is GitHub's own limit on a pull request body, and it
# is here for the reason the 1024-character bound is on the title: past it the
# read went wrong, and the merge should not depend on a platform cap it does
# not enforce itself. It is measured on the JSON string, before NUL removal.
#
# THE MERGE-READY REPORT IS LEFT OUT (crusty round 8). Under auto-drive the
# body is not only a description: the merge-ready skill writes its evidence
# report into it before the merge, and that report says the pull request is
# open and, on a round that found blockers, NOT_MERGE_READY. Nothing refreshes
# it after the last merge-ready round, so committed it would stay wrong on
# `main` for good (#2255 merged with `Verdict: NOT_MERGE_READY` in its body).
# The body is cut at the FIRST line that starts with `<!-- merge-ready-report`,
# the marker the template writes above its report, or with `## Merge
# readiness`, the template's own heading, which every report written before
# the marker existed carries. ASCII case and a trailing CR are ignored. That
# line and everything after it are dropped, then the blank lines before it and
# the CR ending the last line kept. A body with neither line is kept whole. The cut is by line, not by Markdown
# parse: a boundary line inside a fenced block cuts there too, and costs the
# description its tail, never adds the report. One that does not start the
# line, or is indented, does not cut.
#
# `jq -j`, never `jq -r`: -r appends a newline the body does not contain, so
# every squash commit would gain a spurious blank line. NUL is removed because
# neither git nor a bash variable can carry it. Nothing else is removed from a
# body with no report — it lands verbatim, trailing newline included: the `x`
# appended inside the capture is what keeps `$(...)` from stripping it. jq
# prints `c` (cut) or `w` (whole) before the body, and that flag is peeled off;
# output with neither flag is an unreadable body, not a whole one.
#
# jq's own exit status decides, under pipefail, and the `x` is only appended
# when the whole pipeline succeeded. A jq that fails part-way therefore leaves
# MERGE_BODY empty and returns 1, which the caller blocks on — it never becomes
# a short body that `gh` would commit. That is why the caller does not pipe jq
# straight into `gh`: there, a jq failure would hand `gh` an empty body.
# shellcheck disable=SC2034 # MERGE_BODY and MERGE_REPORT_CUT are read by the caller, which sources this file
autodrive_merge_body() {
  local json="${1:-}" body
  MERGE_BODY=""; MERGE_REPORT_CUT=""
  printf '%s' "$json" | jq -e '
      has("body") and ((.body | type) as $t | ($t == "string" or $t == "null"))
      and (((.body // "") | utf8bytelength) <= 65536)' >/dev/null 2>&1 || return 1
  body="$(set -o pipefail; printf '%s' "$json" | jq -j '
      def boundary: rtrimstr("\r") | ascii_downcase
        | startswith("<!-- merge-ready-report") or startswith("## merge readiness");
      def blank: explode | all(. == 32 or . == 9 or . == 13);
      (.body // "") as $b | ($b | split("\n")) as $l
      | (first(range($l | length) | select($l[.] | boundary)) // null) as $i
      | if $i == null then "w" + $b
        else "c" + ($l[:$i] | until(length == 0 or (.[-1] | blank | not); .[:-1])
                   | join("\n") | rtrimstr("\r")) end' 2>/dev/null | tr -d '\000' && printf x)" \
    || return 1
  body="${body%x}"
  case "$body" in
    c*) MERGE_REPORT_CUT="yes" ;;
    w*) MERGE_REPORT_CUT="no" ;;
    *) return 1 ;;
  esac
  MERGE_BODY="${body#?}"
}

# autodrive_merge_record <body> <path>: write <body> to <path>, byte for byte,
# as the record of what this run commits. 0 — written. 1 — not written.
#
# The record is not an input. The caller pipes the body to `gh` from its own
# variable, and neither reads this file back, so a process that rewrites it
# afterwards changes what the record says and nothing that lands on the base
# branch. The commit GitHub creates is the authoritative record; this one
# exists so that what the merge would commit can be read off disk on a dry run
# and on a run that ends NOT_MERGED.
#
# The write is `umask 077; set -C; rm -f`, and that still matters with the
# file out of the trust path. The name is deterministic and the caller runs as
# the user whose files a planted symlink would point at, so following one
# would write a pull request body over an arbitrary file of theirs: the
# unconditional rm removes a symlink or a stale record from an earlier round,
# O_EXCL (set -C) refuses anything that appears at the path after it, and
# mode 0600 whatever the caller's umask keeps the author's text private on a
# shared host.
autodrive_merge_record() {
  local body="${1-}" path="${2:-}"
  [ -n "$path" ] || return 1
  ( umask 077; set -C; rm -f -- "$path"
    printf '%s' "$body" > "$path" ) 2>/dev/null
}

# autodrive_merge_public_text <title> <message> <description>: checks the
# merge text against the terms that must not be published (#3678). The file
# is named by AMPLIHACK_PUBLIC_TEXT_DENY_FILE, which the operator sets; a pull
# request cannot write it. The caller runs this only when the variable is set
# and not empty.
#
# One term per line. A trailing CR and leading and trailing spaces and tabs are
# removed, and blank lines are dropped. There is no comment syntax. The terms
# are held in memory and never written. Each term is a fixed string, matched
# with ASCII case ignored under LC_ALL=C. A readable file with no terms
# matches nothing.
#
# Boundaries apply only at the edges of a term that are word characters
# (letters, digits, underscore). Where a term starts with a word character,
# the character before the match must not be one; where it ends with one, the
# character after the match must not be one. An edge that is any other
# character needs no boundary, since it already separates. So `zorb` does not
# match in `xzorb`, while `/home/zorb` matches in `see x/home/zorb`,
# `https://host/home/zorb` and `host:22/home/zorb/data` (crusty round 2:
# grep -w demanded a boundary at a `/` edge too, and missed those). Every
# occurrence is tried, so a later one can match after an earlier one fails.
#
# Prints a reason for the caller's result line and returns:
#   0  no term matched; prints nothing
#   1  a term matched; the reason names the texts that matched (title,
#      message, description) and the number of terms (file lines) that matched
#      in any of them, and never a term or the path
#   2  the file is not a regular readable file, or it could not be read or
#      searched; the reason names the variable and the path, made printable
#      and cut at 200 bytes
autodrive_merge_public_text() {
  local file="${AMPLIHACK_PUBLIC_TEXT_DENY_FILE:-}" line found count names
  local -a terms=()
  local shown
  shown="$(printf '%s' "$file" | LC_ALL=C tr -c '\040-\176' '?' | head -c 200)"
  local unreadable="AMPLIHACK_PUBLIC_TEXT_DENY_FILE names '${shown}', which is not a regular readable file of terms or could not be read; nothing was merged"
  local unrun="the AMPLIHACK_PUBLIC_TEXT_DENY_FILE check could not run on the squash title, message and description, for example because one is too long to pass to awk; nothing was merged"
  if [ ! -f "$file" ] || [ ! -r "$file" ]; then printf '%s' "$unreadable"; return 2; fi
  while IFS= read -r line || [ -n "$line" ]; do
    line="${line%$'\r'}"
    line="${line#"${line%%[![:blank:]]*}"}"
    line="${line%"${line##*[![:blank:]]}"}"
    if [ -n "$line" ]; then terms+=("$line"); fi
  done < "$file" || { printf '%s' "$unreadable"; return 2; }
  [ "${#terms[@]}" -gt 0 ] || return 0
  # The terms reach awk on a pipe and the texts through its environment, so
  # neither is written to disk nor run through awk's -v escape processing. awk
  # prints the number of terms (file lines) that matched in any text, a tab,
  # and the labels of the texts in which any term matched.
  found="$(printf '%s\n' "${terms[@]}" \
    | AUTODRIVE_DENY_T1="${1-}" AUTODRIVE_DENY_T2="${2-}" AUTODRIVE_DENY_T3="${3-}" LC_ALL=C awk '
      function isword(c) { return c != "" && c ~ /^[A-Za-z0-9_]$/ }
      function hit(text, term,    n, off, p, lead, tail) {
        n = length(term); off = 0
        lead = isword(substr(term, 1, 1)); tail = isword(substr(term, n, 1))
        while ((p = index(substr(text, off + 1), term)) > 0) {
          p += off
          if (!(lead && p > 1 && isword(substr(text, p - 1, 1))) &&
              !(tail && isword(substr(text, p + n, 1)))) return 1
          off = p
        }
        return 0
      }
      { t[++nt] = tolower($0) }
      END {
        x[1] = tolower(ENVIRON["AUTODRIVE_DENY_T1"]); l[1] = "title"
        x[2] = tolower(ENVIRON["AUTODRIVE_DENY_T2"]); l[2] = "message"
        x[3] = tolower(ENVIRON["AUTODRIVE_DENY_T3"]); l[3] = "description"
        count = 0
        for (i = 1; i <= nt; i++) {
          any = 0
          for (j = 1; j <= 3; j++) if (hit(x[j], t[i])) { any = 1; m[j] = 1 }
          count += any
        }
        names = ""
        for (j = 1; j <= 3; j++) if (m[j]) names = names (names == "" ? "" : ", ") l[j]
        printf "%d\t%s", count, names
      }')" || { printf '%s' "$unrun"; return 2; }
  count="${found%%$'\t'*}"; names="${found#*$'\t'}"
  case "$count" in ''|*[!0-9]*) printf '%s' "$unrun"; return 2 ;; esac
  [ "$count" -gt 0 ] || return 0
  printf 'text that must not be published: %s of the terms in the file named by AMPLIHACK_PUBLIC_TEXT_DENY_FILE matched in the %s (of the squash title, the squash message and the PR description); nothing was merged. Rewrite the PR title or description and merge again, or hand off if the task keeps the text' "$count" "$names"
  return 1
}
