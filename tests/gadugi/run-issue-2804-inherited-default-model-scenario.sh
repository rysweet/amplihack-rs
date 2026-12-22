#!/usr/bin/env bash
# Self-asserting gadugi-test scenario body for issue #2804: a recipe agent
# step launches on the model its tier maps to, even when
# AMPLIHACK_DEFAULT_MODEL is set in the environment the run inherited, and
# AMPLIHACK_FORCE_MODEL still pins every step.
#
# This runs the real `amplihack` binary from the outside, through
# `amplihack recipe run` and the pinned recipe runner. Every case runs under
# `env -i` with a fresh HOME and a fresh git project directory of its own. A
# stub `claude` is first on PATH, so nothing real is launched or installed. It
# records its argv, NUL-separated, and its stdin to two files of its own, and
# prints `done`. Nothing inside amplihack is replaced.
#
# The recipe has one agent step that declares `model: "fast"` and one that
# declares `model: "strong"`. Each prompt has a word of its own, so a recorded
# launch says which step it was.
#   default-model-inherited   AMPLIHACK_DEFAULT_MODEL=claude-sonnet-5-5:
#                             fast --model claude-haiku-5-5,
#                             strong --model claude-opus-5-6[1m]
#   force-model-set           AMPLIHACK_FORCE_MODEL=claude-sonnet-5-5:
#                             fast and strong --model claude-sonnet-5-5
#
# The cases check the command line each step receives, and nothing else.
#
# Run by hand: bash tests/gadugi/run-issue-2804-inherited-default-model-scenario.sh
# It builds amplihack with cargo first. Set AMPLIHACK_2804_QA_BIN to an
# amplihack binary to skip the build. On success it prints ALL_CASES_PASSED and
# exits 0.
#
# The cases need recipe-runner-rs (RECIPE_RUNNER_RS_PATH, or on PATH). Without
# it they print SKIP; with AMPLIHACK_2804_QA_REQUIRE_ALL=1 a SKIP fails the
# scenario. CI's Install Smoke Test job installs the pinned runner and runs it
# that way, against the binary it installs.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

WORK="$(mktemp -d -t issue-2804-qa.XXXXXX)" || {
  echo "FAIL: cannot create a temporary directory"; echo "SCENARIO_FAILED"; exit 1
}
chmod 700 "$WORK"
trap 'rm -rf -- "$WORK"' EXIT

# --- the binary under test --------------------------------------------------
BIN="${AMPLIHACK_2804_QA_BIN:-}"
if [ -z "$BIN" ]; then
  # Same build idiom as run-issue-1619-tier-scenario.sh: one awk reads every
  # artifact record and prints the last executable path (issue #1434).
  if ! BIN="$(cd "$REPO_ROOT" && cargo build -p amplihack --bin amplihack --locked \
      --message-format=json-render-diagnostics 2>"$WORK/build.log" \
      | awk 'match($0, /"executable":"[^"]*\/amplihack"/) { bin = substr($0, RSTART + 14, RLENGTH - 15) } END { print bin }')"; then
    echo "FAIL: cargo build -p amplihack --bin amplihack failed"
    tail -40 "$WORK/build.log"
    echo "SCENARIO_FAILED"; exit 1
  fi
fi
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "FAIL: no executable amplihack binary (got '${BIN}')"
  echo "SCENARIO_FAILED"; exit 1
fi
case "$BIN" in
  /*) ;;
  *) BIN="$PWD/$BIN" ;;
esac
echo "binary under test: $BIN"

RUNNER="${RECIPE_RUNNER_RS_PATH:-$(command -v recipe-runner-rs 2>/dev/null || true)}"

# --- the stub Claude Code ---------------------------------------------------
mkdir -p "$WORK/bin"
cat > "$WORK/bin/claude" <<'STUB'
#!/bin/sh
if [ "${1-}" = "--version" ]; then
  printf '%s\n' '2.1.329 (Claude Code)'
  exit 0
fi
umask 077
for a in "$@"; do printf '%s\000' "$a"; done > "$AMPLIHACK_2804_LAUNCH_DIR/launch.$$.argv"
cat > "$AMPLIHACK_2804_LAUNCH_DIR/launch.$$.stdin"
printf 'done\n'
exit 0
STUB
chmod 700 "$WORK/bin/claude"
BASE_PATH="$WORK/bin:/usr/local/bin:/usr/bin:/bin"

# --- the recipe -------------------------------------------------------------
cat > "$WORK/two-tiers.yaml" <<'RECIPE'
name: "issue-2804-two-tiers"
description: "one fast agent step and one strong agent step (issue 2804 QA)"
version: "1.0.0"
context: {}
steps:
  - id: "step-01-fast"
    type: "agent"
    model: "fast"
    prompt: |
      issue-2804-fast-step. Reply with the single word done and stop.
  - id: "step-02-strong"
    type: "agent"
    model: "strong"
    prompt: |
      issue-2804-strong-step. Reply with the single word done and stop.
RECIPE

fail=0
passed=0
pass() { echo "PASS: $1"; passed=$((passed + 1)); }
# flunk <message> <case dir>: the case, the problems and the recorded argv.
# A run that recorded no launch also shows the end of its stderr, which is
# the only account of why the harness was never reached.
flunk() {
  echo "FAIL: $1"
  local dir="${2-}" f found=0
  if [ -n "$dir" ] && [ -d "$dir/launches" ]; then
    for f in "$dir"/launches/launch.*.argv; do
      [ -f "$f" ] || continue
      found=1
      echo "    argv: $(tr '\000' ' ' < "$f")"
    done
    if [ "$found" -eq 0 ] && [ -f "$dir/stderr" ]; then
      tail -8 "$dir/stderr" | sed 's/^/    stderr: /'
    fi
  fi
  fail=1
}

# skip <cases> <why>: a SKIP, or a failure under AMPLIHACK_2804_QA_REQUIRE_ALL=1.
skip() {
  if [ "${AMPLIHACK_2804_QA_REQUIRE_ALL:-0}" = 1 ]; then
    flunk "$1 could not run ($2) and AMPLIHACK_2804_QA_REQUIRE_ALL=1"
  else
    echo "SKIP: $1 ($2)"
  fi
}

qa_git() {
  env -i HOME="$1/home" PATH="$BASE_PATH" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
    GIT_TERMINAL_PROMPT=0 git -C "$1/project" \
    -c user.name=qa -c user.email=qa@example.invalid -c commit.gpgsign=false "${@:2}" \
    </dev/null >/dev/null 2>&1
}

# new_case <id>: a fresh, private directory for case <id>, with a home, a git
# project with one commit (checkout discovery needs a repository), and the
# directories the run and the stub write to.
new_case() {
  local dir="$WORK/case-$1"
  mkdir -p "$dir/home/.amplihack" "$dir/project" "$dir/launches" "$dir/work" \
    "$dir/home/profiles" || return 1
  chmod -R go-rwx "$dir" || return 1
  qa_git "$dir" init -q || return 1
  printf 'issue 2804 QA\n' > "$dir/project/README.md"
  qa_git "$dir" add README.md || return 1
  qa_git "$dir" commit -q -m init || return 1
  printf '%s\n' "$dir"
}

# run_case <dir> [VAR=value ...]: the recipe through amplihack and the pinned
# runner, from the case's project directory under env -i. Only the variables
# a case sets are passed to the run, so the shell running this script cannot change
# a result.
run_case() {
  local dir="$1"; shift
  ( cd "$dir/project" && exec env -i HOME="$dir/home" PATH="$BASE_PATH" TERM=dumb \
      AMPLIHACK_SKIP_AUTO_INSTALL=1 AMPLIHACK_NO_FRESHNESS_CHECK=1 AMPLIHACK_NONINTERACTIVE=1 \
      AMPLIHACK_SKIP_POWER_STEERING=1 AMPLIHACK_SKIP_REFLECTION=1 AMPLIHACK_ROTATE_AUTOSTART=0 \
      AMPLIHACK_GOVERNOR=off AMPLIHACK_USAGE_LIMIT_WAIT=0 AMPLIHACK_CLEANUP_ON_EXIT=0 \
      AMPLIHACK_WORK_ROOT="$dir/work" AMPLIHACK_CLAUDE_PROFILE_ROOT="$dir/home/profiles" \
      AMPLIHACK_LAUNCHER_BINARY="$BIN" AMPLIHACK_AGENT_BINARY=claude \
      AMPLIHACK_CLAUDE_BINARY_PATH="$WORK/bin/claude" \
      RECIPE_RUNNER_RS_PATH="$RUNNER" \
      AMPLIHACK_2804_LAUNCH_DIR="$dir/launches" \
      "$@" \
      "$BIN" recipe run "$WORK/two-tiers.yaml" -w "$dir/project" --no-detach ) \
    </dev/null >"$dir/stdout" 2>"$dir/stderr"
}

# The last value of `--model` (either spelling) in one launch record.
model_of() {
  tr '\000' '\n' < "$1" | awk '
    prev == "--model" { m = $0 }
    /^--model=/ { m = substr($0, 9) }
    { prev = $0 }
    END { print m }'
}

# launch_of <dir> <word>: the argv file of the one launch whose prompt, on
# stdin or the command line, has <word>. Prints nothing unless exactly one
# launch does.
launch_of() {
  local dir="$1" word="$2" f hits=()
  for f in "$dir"/launches/launch.*.argv; do
    [ -f "$f" ] || continue
    if grep -qF -- "$word" "${f%.argv}.stdin" 2>/dev/null \
       || tr '\000' '\n' < "$f" | grep -qF -- "$word"; then
      hits+=("$f")
    fi
  done
  [ "${#hits[@]}" -eq 1 ] && printf '%s\n' "${hits[0]}"
}

# two_step_case <id> <want fast model> <want strong model> [VAR=value ...]
two_step_case() {
  local id="$1" want_fast="$2" want_strong="$3"; shift 3
  local dir
  if ! dir="$(new_case "$id")"; then
    flunk "$id: cannot set up the case"
    return
  fi
  run_case "$dir" "$@"
  local rc=$? problems=() files=() f step word want got
  [ "$rc" -eq 0 ] || problems+=("exit code $rc")
  for f in "$dir"/launches/launch.*.argv; do [ -f "$f" ] && files+=("$f"); done
  if [ "${#files[@]}" -ne 2 ]; then
    problems+=("${#files[@]} launches of claude, want 2")
  else
    for step in fast strong; do
      word="issue-2804-$step-step"
      if [ "$step" = fast ]; then want="$want_fast"; else want="$want_strong"; fi
      f="$(launch_of "$dir" "$word")"
      if [ -z "$f" ]; then
        problems+=("no single launch is the $step step")
        continue
      fi
      got="$(model_of "$f")"
      [ "$got" = "$want" ] || problems+=("$step step --model '$got', want $want")
      if tr '\000' '\n' < "$f" | grep -qx "$step"; then
        problems+=("the tier word reached claude on the $step step")
      fi
    done
  fi
  if [ "${#problems[@]}" -eq 0 ]; then
    pass "$id -> fast ${want_fast}, strong ${want_strong}"
  else
    flunk "$id: ${problems[*]}" "$dir"
  fi
}

if [ -n "$RUNNER" ] && [ -x "$RUNNER" ]; then
  two_step_case default-model-inherited claude-haiku-5-5 'claude-opus-5-6[1m]' \
    AMPLIHACK_DEFAULT_MODEL=claude-sonnet-5-5
  two_step_case force-model-set claude-sonnet-5-5 claude-sonnet-5-5 \
    AMPLIHACK_FORCE_MODEL=claude-sonnet-5-5
else
  skip "default-model-inherited, force-model-set" "no recipe-runner-rs"
fi

echo "cases passed: $passed"
if [ "$fail" -eq 0 ]; then
  echo "issue 2804 inherited default model contract green"
  echo "ALL_CASES_PASSED"
  exit 0
fi
echo "SCENARIO_FAILED"
exit 1
