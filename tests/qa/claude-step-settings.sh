#!/usr/bin/env bash
# Outside-in check for issues #3641 and #3643: the launcher passes a step's
# prompt-cache lifetime and compact skill listing to Claude Code only, and
# only when AMPLIHACK_CLAUDE_STEP_SETTINGS=1.
#
# The built candidate launches a stub `claude` in a sealed environment. The
# stub records its environment and the contents of every `--settings` file it
# was given. HOME and the amplihack home are fixtures.
#
# Usage: tests/qa/claude-step-settings.sh CASE
#   off             switch unset, both inputs set: the child is unchanged
#   on              switch 1, both inputs set: Claude Code gets both settings
#   other           switch 1, both inputs set, `claude` resolves to a
#                   RustyClawd binary: the child gets nothing
#   invalid-switch  a switch value that is not accepted: stderr names the
#                   switch without the value, and the launch goes on as off
#   invalid-input   switch 1 and a lifetime that is not accepted: stderr
#                   names the lifetime variable without the value, and the
#                   launch goes on without a lifetime but with the listing
set -euo pipefail
: "${AMPLIHACK_QA_BINARY:?set AMPLIHACK_QA_BINARY to the built candidate binary}"
candidate=$(realpath "$AMPLIHACK_QA_BINARY")
scenario=${1:?expected off, on, other, invalid-switch or invalid-input}
case "$scenario" in off|on|other|invalid-switch|invalid-input) ;; *) exit 2;; esac

fixture=$(mktemp -d "${TMPDIR:-/tmp}/amplihack-qa-step-settings.XXXXXX")
trap 'rm -rf -- "$fixture"' EXIT
chmod 0700 "$fixture"
home="$fixture/home"
tools="$fixture/tools"
mkdir -p "$home/.amplihack" "$tools"
chmod 0700 "$home" "$home/.amplihack"

claude_name=claude
if [ "$scenario" = other ]; then claude_name=rustyclawd; fi
cat > "$tools/$claude_name" <<'STUB'
#!/bin/sh
if [ "$1" = --version ]; then echo '2.1.319 (Claude Code)'; exit 0; fi
out="$HOME/record"
mkdir -p "$out"
env > "$out/env"
n=0
prev=
for arg in "$@"; do
  if [ "$prev" = --settings ]; then n=$((n + 1)); cat "$arg" > "$out/settings-$n"; fi
  prev=$arg
done
STUB
printf '#!/bin/sh\nexit 0\n' > "$tools/amplihack-hooks"
chmod 755 "$tools/$claude_name" "$tools/amplihack-hooks"

bad_switch=qa-switch-value-not-accepted
bad_ttl=qa-lifetime-value-not-accepted
switch=()
ttl=1h
case "$scenario" in
    off) ;;
    on|other) switch=(AMPLIHACK_CLAUDE_STEP_SETTINGS=1) ;;
    invalid-switch) switch=(AMPLIHACK_CLAUDE_STEP_SETTINGS="$bad_switch") ;;
    invalid-input) switch=(AMPLIHACK_CLAUDE_STEP_SETTINGS=1); ttl=$bad_ttl ;;
esac

status=0
env -i HOME="$home" PATH="$tools:/usr/bin:/bin" AMPLIHACK_HOME="$home/.amplihack" \
    AMPLIHACK_NONINTERACTIVE=1 AMPLIHACK_SKIP_AUTO_INSTALL=1 \
    AMPLIHACK_NO_UPDATE_CHECK=1 AMPLIHACK_NO_FRESHNESS_CHECK=1 \
    AMPLIHACK_CLAUDE_BINARY_PATH="$tools/$claude_name" \
    AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH="$tools/amplihack-hooks" \
    AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL="$ttl" AMPLIHACK_CLAUDE_SKILL_LISTING=compact \
    ${switch[@]+"${switch[@]}"} \
    "$candidate" claude --no-reflection --subprocess-safe \
    > "$fixture/stdout" 2> "$fixture/stderr" || status=$?

fail() {
    echo "FAIL ($scenario): $*" >&2
    echo "--- launcher stderr ---" >&2
    cat "$fixture/stderr" >&2
    exit 1
}
child_has() { grep -q "^$1=" "$home/record/env"; }
child_value() { sed -n "s/^$1=//p" "$home/record/env"; }
keys_in_settings() { cat "$home"/record/settings-* 2>/dev/null | grep -c 'skillListing' || true; }

reported() {
    grep -q "$1" "$fixture/stderr" || fail "stderr does not name $1"
    if grep -q "$2" "$fixture/stderr"; then fail "stderr repeats the value"; fi
}

case "$scenario" in
    invalid-switch)
        [ "$status" -eq 0 ] || fail "the launch exited $status"
        reported AMPLIHACK_CLAUDE_STEP_SETTINGS "$bad_switch"
        [ "$(child_value AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL)" = 1h ] || fail "the lifetime input changed"
        [ "$(child_value AMPLIHACK_CLAUDE_SKILL_LISTING)" = compact ] || fail "the listing input changed"
        if child_has CLAUDE_CODE_PROMPT_CACHE_TTL; then fail "the child got a lifetime"; fi
        [ "$(keys_in_settings)" -eq 0 ] || fail "a settings file has skill-listing keys"
        ;;
    invalid-input)
        [ "$status" -eq 0 ] || fail "the launch exited $status"
        reported AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL "$bad_ttl"
        if child_has CLAUDE_CODE_PROMPT_CACHE_TTL; then fail "the child got a lifetime"; fi
        if child_has AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL; then fail "the lifetime input reached the child"; fi
        if child_has AMPLIHACK_CLAUDE_SKILL_LISTING; then fail "the listing input reached the child"; fi
        grep -q '"skillListingBudgetFraction": 0.0005' "$home"/record/settings-* \
            || fail "no budget fraction key"
        ;;
    off)
        [ "$status" -eq 0 ] || fail "the launch exited $status"
        [ "$(child_value AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL)" = 1h ] || fail "the lifetime input changed"
        [ "$(child_value AMPLIHACK_CLAUDE_SKILL_LISTING)" = compact ] || fail "the listing input changed"
        if child_has CLAUDE_CODE_PROMPT_CACHE_TTL; then fail "the child got a lifetime"; fi
        [ "$(keys_in_settings)" -eq 0 ] || fail "a settings file has skill-listing keys"
        ;;
    on)
        [ "$status" -eq 0 ] || fail "the launch exited $status"
        [ "$(child_value CLAUDE_CODE_PROMPT_CACHE_TTL)" = 1h ] || fail "the child has no 1h lifetime"
        if child_has AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL; then fail "the lifetime input reached the child"; fi
        if child_has AMPLIHACK_CLAUDE_SKILL_LISTING; then fail "the listing input reached the child"; fi
        grep -q '"skillListingBudgetFraction": 0.0005' "$home"/record/settings-* \
            || fail "no budget fraction key"
        grep -q '"skillListingMaxDescChars": 120' "$home"/record/settings-* \
            || fail "no description length key"
        ;;
    other)
        [ "$status" -eq 0 ] || fail "the launch exited $status"
        if child_has CLAUDE_CODE_PROMPT_CACHE_TTL; then fail "the child got a lifetime"; fi
        if child_has AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL; then fail "the lifetime input reached the child"; fi
        if child_has AMPLIHACK_CLAUDE_SKILL_LISTING; then fail "the listing input reached the child"; fi
        [ "$(keys_in_settings)" -eq 0 ] || fail "a settings file has skill-listing keys"
        ;;
esac
echo "PASS ($scenario)"
