#!/usr/bin/env bash
# Self-asserting gadugi-test scenario body for issue #1621: a recipe agent
# step that its own harness cannot run runs again on a configured overflow
# harness.
#
# Black boxes, all shipped code, run unchanged: the real binary's
# `claude --subprocess-safe` supervision, its limit and login readings, its
# overflow choice, its `amplihack codex` launch, the run's overflow state and
# its `amplihack.recipe.agent_harness` lines and step records.
#
# Stand-ins, in $WORK/tools: a stub `claude` named by
# AMPLIHACK_CLAUDE_BINARY_PATH, which counts its calls, keeps its stdin and
# prints $CLAUDE_MESSAGE on stderr and exits 1 on its first $FAIL_CALLS calls;
# and a stub `codex` on PATH, which counts its calls, keeps its stdin, writes
# `codex final <n>` to its `--output-last-message` file, or prints
# $CODEX_MESSAGE on stderr and exits 1. Nothing reaches a real account, a real
# agent or the network.
#
# Each step is started in the recipe runner's Claude form
# (`--system-prompt-file F -p --model fast`, the task on a pipe), with
# AMPLIHACK_RECIPE_RUN_ID, AMPLIHACK_RUN_DIR and AMPLIHACK_RECIPE_LOG set as
# the runner sets them. No case waits: a spend limit is replaced by the
# overflow run, and the cases that keep a step on Claude use a rejected login,
# which fails at once. The scenario takes seconds.
#
# Every command runs under `env -i` with an explicit allowlist (scenario_env
# below): no token, key or setting from the caller's environment reaches it,
# HOME is a scratch folder with AMPLIHACK_HOME and CODEX_HOME unset, and the
# real ~/.claude, ~/.codex and ~/.amplihack are never read or written.
# Everything is created under one mktemp folder that the EXIT trap removes.
#
# The cases:
#   1. switch_unset_keeps_claude: no overflow list; a rejected login fails the
#      step and Codex is never started.
#   2. spend_limit_runs_on_codex: `agent.overflow_harnesses = ["codex"]`; a
#      spend limit runs the step on Codex with the runner's Codex envelope,
#      the step's output is Codex's final message, and the record and the log
#      line give codex, claude and spend_limit.
#   3. later_step_stays_then_returns: the next step starts on Codex and never
#      starts Claude; after a login change the step after it runs on Claude
#      and the run's overflow state is gone.
#   4. explicit_choice_is_kept: an untagged AMPLIHACK_AGENT_BINARY=claude with
#      the variable set; a rejected login fails the step on Claude.
#   5. codex_not_logged_in_keeps_claude: no Codex auth.json; the step fails
#      on Claude.
#   6. codex_limit_goes_back: Codex reports exhausted credits after a
#      rejected login; the step fails as it would have, and no state is left.
#
# Where it runs: CI's "Install Smoke Test" job (.github/workflows/ci.yml)
# runs this script directly against the amplihack binary that job installs.
# CI does not run gadugi-test itself; tests/gadugi/scenarios/
# issue-1621-harness-overflow.yaml wraps this script for anyone running it
# through gadugi-test by hand.
#
# Run by hand: bash tests/gadugi/run-issue-1621-harness-overflow-scenario.sh
# It builds amplihack with cargo first. Set AMPLIHACK_1621_QA_BIN to an
# amplihack binary to skip the build. On success it prints ALL_CASES_PASSED
# and exits 0; otherwise SCENARIO_FAILED and exit 1.
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"

for c in grep sed awk cmp; do
  p="$(command -v "$c" 2>/dev/null)"
  case "$p" in
    /*) ;;
    *) echo "FAIL: $c is required"; echo "SCENARIO_FAILED"; exit 1 ;;
  esac
done

WORK="$(mktemp -d "${TMPDIR:-/tmp}/issue-1621-qa.XXXXXX")" || {
  echo "FAIL: cannot create a temporary directory"; echo "SCENARIO_FAILED"; exit 1
}
WORK="$(cd "$WORK" && pwd -P)" || { echo "FAIL: cannot resolve the temporary directory"; echo "SCENARIO_FAILED"; exit 1; }
trap 'chmod -R -- u+rwx "$WORK" 2>/dev/null; rm -rf -- "$WORK"' EXIT
SYS_PATH="/usr/local/bin:/usr/bin:/bin"

# --- the binary under test --------------------------------------------------
BIN="${AMPLIHACK_1621_QA_BIN:-}"
if [ -z "$BIN" ]; then
  if ! BIN="$(cd "$REPO_ROOT" && cargo build -p amplihack --bin amplihack --locked \
      --message-format=json-render-diagnostics 2>"$WORK/build.log" \
      | awk 'match($0, /"executable":"[^"]*\/amplihack"/) { bin = substr($0, RSTART + 14, RLENGTH - 15) } END { print bin }')"; then
    echo "FAIL: cargo build -p amplihack --bin amplihack failed"
    tail -n 40 "$WORK/build.log"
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

TOOLS="$WORK/tools"
mkdir -p -- "$TOOLS" "$WORK/tmp" || { echo "FAIL: cannot create the scratch folders"; echo "SCENARIO_FAILED"; exit 1; }

# --- the stand-ins ----------------------------------------------------------
cat > "$TOOLS/claude" <<'STUB'
#!/bin/sh
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
step="${STEP:-0}"
n=$(( $(cat "$RECORD_DIR/claude.count.$step" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$RECORD_DIR/claude.count.$step"
cat > "$RECORD_DIR/claude.stdin.$step.$n"
echo "claude output $n"
if [ "$n" -le "${FAIL_CALLS:-0}" ]; then
  printf '%s\n' "$CLAUDE_MESSAGE" >&2
  exit 1
fi
exit 0
STUB
cat > "$TOOLS/codex" <<'STUB'
#!/bin/sh
case "$1" in
  --version) echo 'codex-cli 0.166.0'; exit 0 ;;
  plugin)
    case "$2" in
      list) echo '{"installed":[]}' ;;
      *) echo '{"ok":true}' ;;
    esac
    exit 0 ;;
esac
n=$(( $(cat "$RECORD_DIR/codex.count" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$RECORD_DIR/codex.count"
prev=
out=
for a in "$@"; do
  if [ "$prev" = "--output-last-message" ]; then out=$a; fi
  prev=$a
done
cat > "$RECORD_DIR/codex.stdin.$n"
if [ -n "${CODEX_MESSAGE:-}" ]; then
  printf '%s\n' "$CODEX_MESSAGE" >&2
  exit 1
fi
printf 'codex final %s\n' "$n" > "$out"
echo "codex transcript $n"
exit 0
STUB
printf '#!/bin/sh\nexit 0\n' > "$TOOLS/codex-code-mode-host"
printf '#!/bin/sh\necho v22.14.0\n' > "$TOOLS/node"
chmod 755 "$TOOLS/claude" "$TOOLS/codex" "$TOOLS/codex-code-mode-host" "$TOOLS/node" \
  || { echo "FAIL: cannot write the stand-ins"; echo "SCENARIO_FAILED"; exit 1; }

SPEND="You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage"
NOT_LOGGED_IN="Not logged in · Please run /login"
CREDITS="Your workspace is out of credits. Add credits to continue."
SYSTEM_TEXT="You are a recipe step."
TASK_TEXT="Do the task."

# --- one case's folders ---------------------------------------------------------
# new_case <name>: a fresh HOME, Claude config, run folder, recipe log and
# record folder, with Codex logged in.
new_case() {
  CASE="$WORK/$1"
  HOME_DIR="$CASE/home"; CONFIG="$CASE/claude-config"; RECORDS="$CASE/records"
  RUN_DIR="$CASE/run"; LOG="$CASE/recipe.log"; PROMPT_DIR="$CASE/prompt"
  mkdir -p -- "$HOME_DIR/.codex" "$CONFIG" "$RECORDS" "$RUN_DIR" "$PROMPT_DIR" "$CASE/profiles"
  chmod 700 "$CASE/profiles"
  printf '%s' "$SYSTEM_TEXT" > "$PROMPT_DIR/agent-system-prompt.md"
  printf '{}' > "$HOME_DIR/.codex/auth.json"
  chmod 600 "$HOME_DIR/.codex/auth.json"
}

# scenario_env <command...>: runs the command with only the variables below.
#   PATH, HOME, TMPDIR, LANG, TZ        scratch folders and a fixed locale
#   AMPLIHACK_CLAUDE_PROFILE_ROOT       an empty private profile root
#   CLAUDE_CONFIG_DIR                   a scratch Claude config, never ~/.claude
#   AMPLIHACK_CLAUDE_BINARY_PATH        the stub claude
#   RECORD_DIR, STEP, FAIL_CALLS,
#   CLAUDE_MESSAGE, CODEX_MESSAGE       the stand-ins' own inputs
#   AMPLIHACK_RECIPE_RUN_ID,
#   AMPLIHACK_RUN_DIR,
#   AMPLIHACK_RECIPE_LOG                what the recipe runner gives a step
#   AMPLIHACK_AGENT_BINARY(_SOURCE)     the run's harness, tagged as the
#                                       session's unless a case says otherwise
#   AMPLIHACK_OVERFLOW_HARNESSES        only when a case sets OVERFLOW
#   AMPLIHACK_NONINTERACTIVE            the shape a recipe step runs in
#   AMPLIHACK_NO_FRESHNESS_CHECK,
#   AMPLIHACK_SKIP_AUTO_INSTALL,
#   AMPLIHACK_SKIP_POWER_STEERING,
#   AMPLIHACK_SKIP_REFLECTION           no install, update or reflection work
#   AMPLIHACK_ROTATE_AUTOSTART=0        no detached rotator outlives the scenario
#   AMPLIHACK_GOVERNOR=off              the capacity governor stays out of it
scenario_env() {
  local overflow=()
  if [ -n "${OVERFLOW:-}" ]; then overflow=(AMPLIHACK_OVERFLOW_HARNESSES="$OVERFLOW"); fi
  local source=(AMPLIHACK_AGENT_BINARY_SOURCE=session:claude)
  if [ -n "${UNTAGGED:-}" ]; then source=(); fi
  env -i \
    PATH="$TOOLS:$SYS_PATH" \
    HOME="$HOME_DIR" \
    TMPDIR="$WORK/tmp" \
    LANG=C \
    TZ=UTC \
    AMPLIHACK_CLAUDE_PROFILE_ROOT="$CASE/profiles" \
    CLAUDE_CONFIG_DIR="$CONFIG" \
    AMPLIHACK_CLAUDE_BINARY_PATH="$TOOLS/claude" \
    RECORD_DIR="$RECORDS" \
    STEP="${STEP:-1}" \
    FAIL_CALLS="${FAIL_CALLS:-1}" \
    CLAUDE_MESSAGE="${CLAUDE_MESSAGE:-$SPEND}" \
    CODEX_MESSAGE="${CODEX_MESSAGE:-}" \
    AMPLIHACK_RECIPE_RUN_ID=run-1621-qa \
    AMPLIHACK_RUN_DIR="$RUN_DIR" \
    AMPLIHACK_RECIPE_LOG="$LOG" \
    AMPLIHACK_AGENT_BINARY=claude \
    ${source[@]+"${source[@]}"} \
    ${overflow[@]+"${overflow[@]}"} \
    AMPLIHACK_NONINTERACTIVE=1 \
    AMPLIHACK_NO_FRESHNESS_CHECK=1 \
    AMPLIHACK_SKIP_AUTO_INSTALL=1 \
    AMPLIHACK_SKIP_POWER_STEERING=1 \
    AMPLIHACK_SKIP_REFLECTION=1 \
    AMPLIHACK_ROTATE_AUTOSTART=0 \
    AMPLIHACK_GOVERNOR=off \
    "$@"
}

# run_step: one step in the runner's Claude form, its task on a pipe. Sets
# STEP_EXIT, and keeps its stdout and stderr in the case folder. No case
# waits, and nothing here is timed.
run_step() {
  local out="$CASE/step.$STEP.out" err="$CASE/step.$STEP.err"
  printf '%s' "$TASK_TEXT" | (cd "$CASE" && scenario_env "$BIN" claude --subprocess-safe -- \
    --system-prompt-file "$PROMPT_DIR/agent-system-prompt.md" -p --model fast) >"$out" 2>"$err"
  STEP_EXIT=$?
}

count() { cat "$1" 2>/dev/null || echo 0; }
claude_calls() { count "$RECORDS/claude.count.$STEP"; }
codex_calls() { count "$RECORDS/codex.count"; }
# log_has <word> <key=value>...: a line of the recipe log with this event word
# and every one of these fields.
log_has() {
  local event="$1"; shift
  local line
  while IFS= read -r line; do
    case "$line" in "amplihack.recipe.agent_harness $event "*) ;; *) continue ;; esac
    local ok=1 kv
    for kv in "$@"; do
      case " $line " in *" $kv "*) ;; *) ok=0 ;; esac
    done
    [ "$ok" = 1 ] && return 0
  done < "$LOG"
  return 1
}
# record_field <n> <field>: field of record n (from 1) in agent-harness.jsonl.
record_field() {
  sed -n "${1}p" "$RUN_DIR/agent-harness.jsonl" 2>/dev/null \
    | grep -o "\"$2\":\"[a-z_]*\"" | sed 's/.*:"\(.*\)"/\1/'
}

FAILED=0
pass() { echo "PASS: $1 - $2"; }
fail() {
  echo "FAIL: $1 - $2"
  [ -f "$CASE/step.$STEP.err" ] && tail -n 20 "$CASE/step.$STEP.err"
  FAILED=1
}

# --- case 1 -----------------------------------------------------------------
new_case switch_unset
STEP=1 OVERFLOW="" CLAUDE_MESSAGE="$NOT_LOGGED_IN"
run_step
if [ "$STEP_EXIT" -ne 0 ] && [ "$(codex_calls)" = 0 ] && [ "$(claude_calls)" = 1 ] \
    && [ ! -e "$RUN_DIR/agent-harness.jsonl" ]; then
  pass switch_unset_keeps_claude "exit=$STEP_EXIT codex_calls=0 no record"
else
  fail switch_unset_keeps_claude "exit=$STEP_EXIT codex_calls=$(codex_calls) claude_calls=$(claude_calls)"
fi

# --- cases 2 and 3 ---------------------------------------------------------------
new_case overflow
mkdir -p -- "$HOME_DIR/.amplihack"
printf '[agent]\noverflow_harnesses = ["codex"]\n' > "$HOME_DIR/.amplihack/config.toml"
chmod 600 "$HOME_DIR/.amplihack/config.toml"
printf '# System instructions\n%s\n\n# Task instructions\n%s' "$SYSTEM_TEXT" "$TASK_TEXT" > "$CASE/envelope"
STEP=1 OVERFLOW="" CLAUDE_MESSAGE="$SPEND"
run_step
if [ "$STEP_EXIT" -eq 0 ] && [ "$(claude_calls)" = 1 ] && [ "$(codex_calls)" = 1 ] \
    && cmp -s "$CASE/envelope" "$RECORDS/codex.stdin.1" \
    && grep -qx 'codex final 1' "$CASE/step.1.out" \
    && [ "$(record_field 1 harness)" = codex ] \
    && [ "$(record_field 1 overflow_from)" = claude ] \
    && [ "$(record_field 1 overflow_reason)" = spend_limit ] \
    && log_has overflow from=claude to=codex reason=spend_limit \
    && [ -f "$RUN_DIR/harness-overflow.json" ]; then
  pass spend_limit_runs_on_codex "codex_calls=1 envelope matches record=codex/claude/spend_limit"
else
  fail spend_limit_runs_on_codex "exit=$STEP_EXIT claude_calls=$(claude_calls) codex_calls=$(codex_calls) record=$(record_field 1 harness)"
fi

STEP=2
run_step
step2_claude=$(claude_calls)
toggle_ok=0
printf '{}' > "$CONFIG/.credentials.json" && chmod 600 "$CONFIG/.credentials.json" && toggle_ok=1
STEP=3 FAIL_CALLS=0
run_step
if [ "$step2_claude" = 0 ] && [ "$(codex_calls)" = 2 ] && [ "$toggle_ok" = 1 ] \
    && [ "$STEP_EXIT" -eq 0 ] && [ "$(claude_calls)" = 1 ] \
    && [ "$(record_field 2 harness)" = codex ] && [ "$(record_field 3 harness)" = claude ] \
    && log_has returned to=claude reason=login_changed \
    && [ ! -e "$RUN_DIR/harness-overflow.json" ]; then
  pass later_step_stays_then_returns "step2 claude_calls=0, step3 on claude after a login change, state removed"
else
  fail later_step_stays_then_returns "step2_claude=$step2_claude codex_calls=$(codex_calls) step3 exit=$STEP_EXIT claude_calls=$(claude_calls)"
fi
FAIL_CALLS=1

# --- case 4 -----------------------------------------------------------------
new_case explicit
STEP=1 OVERFLOW=codex UNTAGGED=1 CLAUDE_MESSAGE="$NOT_LOGGED_IN"
run_step
if [ "$STEP_EXIT" -ne 0 ] && [ "$(codex_calls)" = 0 ] && [ "$(record_field 1 harness)" = claude ] \
    && log_has skipped reason=explicit_choice; then
  pass explicit_choice_is_kept "exit=$STEP_EXIT codex_calls=0 skipped reason=explicit_choice"
else
  fail explicit_choice_is_kept "exit=$STEP_EXIT codex_calls=$(codex_calls)"
fi
UNTAGGED=""

# --- case 5 -----------------------------------------------------------------
new_case not_logged_in
rm -f -- "$HOME_DIR/.codex/auth.json"
STEP=1 OVERFLOW=codex CLAUDE_MESSAGE="$NOT_LOGGED_IN"
run_step
if [ "$STEP_EXIT" -ne 0 ] && [ "$(codex_calls)" = 0 ] \
    && log_has skipped harness=codex reason=not_logged_in; then
  pass codex_not_logged_in_keeps_claude "exit=$STEP_EXIT codex_calls=0"
else
  fail codex_not_logged_in_keeps_claude "exit=$STEP_EXIT codex_calls=$(codex_calls)"
fi

# --- case 6 -----------------------------------------------------------------
new_case codex_limit
STEP=1 OVERFLOW=codex CLAUDE_MESSAGE="$NOT_LOGGED_IN" CODEX_MESSAGE="$CREDITS"
run_step
if [ "$STEP_EXIT" -ne 0 ] && [ "$(codex_calls)" = 1 ] && [ "$(claude_calls)" = 1 ] \
    && [ ! -e "$RUN_DIR/harness-overflow.json" ] \
    && log_has overflow_ended harness=codex reason=usage_limit \
    && [ "$(record_field 1 harness)" = claude ]; then
  pass codex_limit_goes_back "exit=$STEP_EXIT codex_calls=1 no state"
else
  fail codex_limit_goes_back "exit=$STEP_EXIT codex_calls=$(codex_calls) claude_calls=$(claude_calls)"
fi
CODEX_MESSAGE=""

if [ "$FAILED" = 0 ]; then
  echo "ALL_CASES_PASSED"
  exit 0
fi
echo "SCENARIO_FAILED"
exit 1
