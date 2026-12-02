#!/usr/bin/env bash
# Outside-in QA for one grouped follow-up issue per pull request (#3564).
# Drives autodrive_followups.sh `group` and `file --minor-issues one_per_pr`
# against a stand-in gh that keeps a repository's issues as JSON files and
# answers the REST list and PATCH calls the tool makes. HOME, TMPDIR, the
# state dir and gh's config are fixtures with 0700 roots; no real login or
# network is used.
#
# Usage: bash tests/qa/autodrive-minor-issues.sh group|rounds|file
#   group   three findings of one PR become one follow-up issue with three
#           checklist items and the marker line
#   rounds  a second round repeats one finding and adds one: the same issue
#           gains one item, and a closed grouped issue is never reused
#   file    the crusty loop's follow-up set filed with --minor-issues
#           one_per_pr: one issue, one followups.tsv row per finding, and
#           check passes
set -uo pipefail
scenario=${1:?expected group, rounds or file}
case "$scenario" in group|rounds|file) ;; *) echo "unknown scenario: $scenario" >&2; exit 2 ;; esac
repo_root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
tool="$repo_root/amplifier-bundle/tools/autodrive_followups.sh"
fixture=$(mktemp -d "${TMPDIR:-/tmp}/autodrive-minor-issues-qa.XXXXXX") || exit 1
trap 'rm -rf -- "$fixture"' EXIT
chmod 700 "$fixture"
mkdir -m 700 "$fixture/home" "$fixture/tmp" "$fixture/state" "$fixture/gh-config" "$fixture/bin" "$fixture/repo"
mkdir -m 700 "$fixture/repo/issues"
state="$fixture/state"; log="$fixture/repo"; : > "$log/gh.log"

cat > "$fixture/bin/gh" <<'GH'
#!/usr/bin/env bash
# Stand-in gh: repository o/r with PR #7; issues in $QA_REPO/issues/<n>.json.
set -u
r="${QA_REPO:?}"; store="$r/issues"
( IFS=$'\x1f'; printf '%s\n' "$*" ) >> "$r/gh.log"
shopt -s nullglob
args=("$@"); jqf=""; title=""; body=""
for ((i=0; i<${#args[@]}; i++)); do
  case "${args[$i]}" in
    --jq) jqf="${args[$((i+1))]}" ;;
    --title) title="${args[$((i+1))]}" ;;
    --body-file) body="${args[$((i+1))]}" ;;
  esac
done
case "${1:-} ${2:-}" in
  "pr view")
    pr='{"url":"https://github.com/o/r/pull/7","body":"Fixes #3564.","title":"Widget"}'
    if [ -n "$jqf" ]; then printf '%s' "$pr" | jq -r "$jqf"; else printf '%s\n' "$pr"; fi ;;
  "label create") exit 0 ;;
  "issue comment") printf 'https://github.com/o/r/issues/%s#issuecomment-1\n' "${3:-0}" ;;
  "issue create")
    files=("$store"/*.json); n=$((101 + ${#files[@]}))
    jq -n --argjson n "$n" --arg t "$title" --rawfile b "$body" \
      '{number:$n, title:$t, body:$b, state:"open", labels:[{name:"follow-up"}]}' > "$store/$n.json"
    printf 'https://github.com/o/r/issues/%s\n' "$n" ;;
  "api "*)
    shift; method=GET; input=""; endpoint=""
    while [ $# -gt 0 ]; do
      case "$1" in
        -X) method="$2"; shift 2 ;; --input) input="$2"; shift 2 ;;
        -*) shift ;; *) endpoint="$1"; shift ;;
      esac
    done
    case "$method $endpoint" in
      "GET repos/o/r/issues?labels=follow-up&state=open&per_page=100")
        for f in "$store"/*.json; do jq -c 'select(.state == "open") | [.]' "$f"; done ;;
      "PATCH repos/o/r/issues/"*)
        n="${endpoint##*/}"
        jq --slurpfile p "$input" '.body = $p[0].body' "$store/$n.json" > "$store/.tmp" && mv "$store/.tmp" "$store/$n.json"
        cat "$store/$n.json" ;;
      *) echo "stand-in gh: unexpected api call: $method $endpoint" >&2; exit 1 ;;
    esac ;;
  *) echo "stand-in gh: unexpected call: $*" >&2; exit 1 ;;
esac
GH
chmod 700 "$fixture/bin/gh"

run_tool() { # run_tool <tool arguments...>: fixtures first on PATH, no token
  env -u GH_TOKEN -u GITHUB_TOKEN -u GH_HOST -u BASH_ENV -u GIT_DIR -u GIT_WORK_TREE \
    -u AMPLIHACK_HOME -u CODEX_HOME \
    HOME="$fixture/home" TMPDIR="$fixture/tmp" GH_CONFIG_DIR="$fixture/gh-config" \
    PATH="$fixture/bin:$PATH" QA_REPO="$log" bash "$tool" "$@"
}

fails=0
check() { # check <description> <command...>
  local what=$1; shift
  if "$@"; then echo "PASS: $what"; else echo "FAIL: $what"; fails=$((fails + 1)); fi
}
findings() { # findings <file> <id>...: one JSON line per id
  local f=$1; shift; : > "$f"
  for id in "$@"; do
    jq -cn --arg id "$id" '{id:$id, summary:("Tidy " + $id), evidence:($id + ".rs line 1"), reason:"More than a few lines."}' >> "$f"
  done
}
items() { grep -o '<!-- finding=[A-Za-z0-9._-]* -->' "$log/issues/$1.json" | sort -u | wc -l | tr -d ' '; }
creates() { grep -c $'^issue\x1fcreate' "$log/gh.log"; }
patches() { grep -c $'^api\x1f-X\x1fPATCH' "$log/gh.log"; }
show() { echo "gh calls:"; tr '\037' ' ' < "$log/gh.log" | cut -c 1-160 | sed 's/^/  gh /'; }
marker='<!-- autodrive-minor-issue repo=o/r pr=7 -->'

case "$scenario" in
  group)
    findings "$fixture/r1.jsonl" naming-1 docs-2 style-3
    url=$(run_tool group --repo o/r --pr 7 --findings "$fixture/r1.jsonl"); rc=$?
    echo "group exit $rc: $url"; show
    check "group exits 0 and prints the issue URL" test "$rc:$url" = "0:https://github.com/o/r/issues/101"
    check "one issue is created" test "$(creates)" = 1
    check "the issue has three checklist items" test "$(items 101)" = 3
    check "the body has the marker line once" test "$(jq -r .body "$log/issues/101.json" | grep -cxF "$marker")" = 1
    check "no search and no GraphQL call" test "$(grep -c -e 'search/' -e graphql "$log/gh.log")" = 0 ;;
  rounds)
    findings "$fixture/r1.jsonl" naming-1 docs-2 style-3
    run_tool group --repo o/r --pr 7 --findings "$fixture/r1.jsonl" > /dev/null
    findings "$fixture/r2.jsonl" docs-2 perf-4 perf-4
    url=$(run_tool group --repo o/r --pr 7 --findings "$fixture/r2.jsonl"); rc=$?
    echo "second round exit $rc: $url"
    check "the second round reuses the issue" test "$rc:$url" = "0:https://github.com/o/r/issues/101"
    check "no second issue is created" test "$(creates)" = 1
    check "one PATCH adds the new item" test "$(patches)" = 1
    check "the issue has four distinct items" test "$(items 101)" = 4
    jq '.state = "closed"' "$log/issues/101.json" > "$fixture/closed.json" && mv "$fixture/closed.json" "$log/issues/101.json"
    findings "$fixture/r3.jsonl" later-5
    url=$(run_tool group --repo o/r --pr 7 --findings "$fixture/r3.jsonl"); rc=$?
    echo "after the issue was closed, exit $rc: $url"; show
    check "a closed grouped issue is not reused" test "$rc:$url" = "0:https://github.com/o/r/issues/102"
    check "the new issue has one item" test "$(items 102)" = 1 ;;
  file)
    for id in naming-1 docs-2 style-3; do
      jq -cn --arg id "$id" '{id:$id, summary:("Tidy " + $id), evidence:"a.rs line 2"}'
    done > "$state/followups.jsonl"
    chmod 600 "$state/followups.jsonl"
    out=$(run_tool file --state-dir "$state" --pr 7 --task-id 3564 --minor-issues one_per_pr 2>"$fixture/file.err"); rc=$?
    echo "file exit $rc: $out"; cat "$fixture/file.err"; show
    check "file exits 0 and reports followups-ok 3" test "$rc:$out" = "0:followups-ok 3"
    check "one issue is created" test "$(creates)" = 1
    check "the issue has three checklist items" test "$(items 101)" = 3
    check "every followups.tsv row points at that issue" test "$(cut -f 2 "$state/followups.tsv" | sort -u)" = 101
    check "check passes" run_tool check --state-dir "$state" --pr 7 ;;
esac
echo "$fails failure(s)"
[ "$fails" = 0 ]
