#!/usr/bin/env bash
# Behaviour test for issue #3806: line matches in amplifier-bundle/tools read
# their whole input, so a present line is found under pipefail.
#
# Under `set -o pipefail`, a printf of the text piped into `grep -q P` can return 141
# when grep exits at its first match and the writer is still writing. Text
# larger than a pipe buffer (64 KiB) makes that race possible, and a present
# line then reads as missing. The tools now pass the text to grep as a
# here-string. This test runs the real changed code:
#
#   1. build_mentions_allowed (autodrive_build_lib.sh) with an allow file whose
#      mention and closing-reference lists are each larger than 64 KiB and
#      start with the target. Each case runs 20 times.
#   2. hook_repair_refusal_check (workflow_hook_repair.sh) with snapshot files,
#      HEAD changed and HEAD unchanged.
#   3. verify_pushed_ref.sh's SHA-shape check: a 40-hex SHA passes, another
#      value is refused with exit 2.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TOOLS="${REPO_ROOT}/amplifier-bundle/tools"

PASS_COUNT=0
FAIL_COUNT=0
pass() { printf '  PASS[%s]: %s\n' "$1" "$2"; PASS_COUNT=$((PASS_COUNT + 1)); }
fail() { printf '  FAIL[%s]: %s\n' "$1" "$2"; FAIL_COUNT=$((FAIL_COUNT + 1)); }

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT

echo "=== issue #3806: full-read line matches under pipefail ==="

# --- 1. build_mentions_allowed on lists larger than 64 KiB. ---
(
  # shellcheck source=../amplifier-bundle/tools/autodrive_build_lib.sh
  . "${TOOLS}/autodrive_build_lib.sh"
  set -euo pipefail
  # Read by build_mentions_allowed, which shellcheck cannot follow here.
  # shellcheck disable=SC2034
  BUILD_REPO_NAME="example/repo" RECIPE_VAR_issue_number="" RECIPE_VAR_closing_reference=""
  allow="${TMP}/allow.txt"
  {
    printf '@target-user\nFixes #3806\n'
    for i in $(seq 100000 125000); do
      printf '@filler-%s Fixes #%s\n' "$i" "$i"
    done
  } >"${allow}"
  mentions="$(tr '`' ' ' <"${allow}" | _build_mentions)"
  keys="$(tr '`' ' ' <"${allow}" | _build_closing_keys "${BUILD_REPO_NAME}")"
  if [ "${#mentions}" -gt 131072 ] && [ "${#keys}" -gt 131072 ]; then
    pass "1-fixture-size" "mention list ${#mentions} bytes, closing list ${#keys} bytes, both over 128 KiB"
  else
    fail "1-fixture-size" "mention list ${#mentions} bytes, closing list ${#keys} bytes, want both over 128 KiB"
  fi

  printf 'Thanks @target-user.\n\nFixes #3806\n' >"${TMP}/present.txt"
  printf 'Thanks @absent-user.\n' >"${TMP}/absent-mention.txt"
  printf 'Fixes #99\n' >"${TMP}/absent-ref.txt"

  missed=0
  for _ in $(seq 1 20); do
    out=""
    out="$(build_mentions_allowed "${TMP}/present.txt" "${allow}")" || missed=$((missed + 1))
  done
  if [ "${missed}" -eq 0 ]; then
    pass "1-present" "a mention and a closing reference first in a list over 64 KiB are found on 20 of 20 runs"
  else
    fail "1-present" "a present mention or closing reference was refused on ${missed} of 20 runs (last: ${out})"
  fi

  rc=0; out="$(build_mentions_allowed "${TMP}/absent-mention.txt" "${allow}")" || rc=$?
  if [ "${rc}" -eq 1 ] && [ "${out}" = "mention @absent-user" ]; then
    pass "1-absent-mention" "a mention not in the allow file is refused"
  else
    fail "1-absent-mention" "an absent mention gave rc=${rc} out='${out}', want rc=1"
  fi

  rc=0; out="$(build_mentions_allowed "${TMP}/absent-ref.txt" "${allow}")" || rc=$?
  if [ "${rc}" -eq 1 ] && [ "${out}" = "closing reference 99" ]; then
    pass "1-absent-ref" "a closing reference not in the allow file is refused"
  else
    fail "1-absent-ref" "an absent closing reference gave rc=${rc} out='${out}', want rc=1"
  fi
  printf '%s %s\n' "${PASS_COUNT}" "${FAIL_COUNT}" >"${TMP}/counts.1"
)
read -r p f <"${TMP}/counts.1"
PASS_COUNT=$((PASS_COUNT + p)); FAIL_COUNT=$((FAIL_COUNT + f))

# --- 2. hook_repair_refusal_check: HEAD changed and HEAD unchanged. ---
(
  # shellcheck source=../amplifier-bundle/tools/workflow_hook_repair.sh
  . "${TOOLS}/workflow_hook_repair.sh"
  set -euo pipefail
  PASS_COUNT=0; FAIL_COUNT=0
  printf 'HEAD\taaaa\ngit-refs\tbbbb\n' >"${TMP}/before"
  printf 'HEAD\tcccc\ngit-refs\tbbbb\n' >"${TMP}/after-head"
  printf 'HEAD\taaaa\ngit-refs\tdddd\n' >"${TMP}/after-refs"

  rc=0; out="$(hook_repair_refusal_check "${TMP}/before" "${TMP}/after-head")" || rc=$?
  if [ "${rc}" -eq 0 ] && [ "${out}" = "agent-moved-head" ]; then
    pass "2-head-present" "a moved HEAD is reported as agent-moved-head"
  else
    fail "2-head-present" "a moved HEAD gave rc=${rc} out='${out}'"
  fi

  rc=0; out="$(hook_repair_refusal_check "${TMP}/before" "${TMP}/after-refs")" || rc=$?
  if [ "${rc}" -eq 0 ] && [ "${out}" = "agent-changed-refs: git-refs" ]; then
    pass "2-head-absent" "changed refs with HEAD unchanged are reported as agent-changed-refs"
  else
    fail "2-head-absent" "changed refs gave rc=${rc} out='${out}'"
  fi
  printf '%s %s\n' "${PASS_COUNT}" "${FAIL_COUNT}" >"${TMP}/counts.2"
)
read -r p f <"${TMP}/counts.2"
PASS_COUNT=$((PASS_COUNT + p)); FAIL_COUNT=$((FAIL_COUNT + f))

# --- 3. verify_pushed_ref.sh SHA-shape check. ---
REMOTE="${TMP}/remote.git"
WORK="${TMP}/work"
git init --quiet --bare "${REMOTE}"
git init --quiet "${WORK}"
git -C "${WORK}" -c user.email=t@example.com -c user.name=Test \
  commit --quiet --allow-empty -m "base commit"
git -C "${WORK}" push --quiet "${REMOTE}" HEAD:refs/heads/topic
SHA="$(git -C "${WORK}" rev-parse HEAD)"

rc=0; bash "${TOOLS}/verify_pushed_ref.sh" "${REMOTE}" topic "${SHA}" >/dev/null 2>&1 || rc=$?
if [ "${rc}" -eq 0 ]; then
  pass "3-valid-sha" "a 40-hex SHA that matches the remote passes"
else
  fail "3-valid-sha" "a matching 40-hex SHA returned ${rc}, want 0"
fi

rc=0; bash "${TOOLS}/verify_pushed_ref.sh" "${REMOTE}" topic "not-a-sha" >/dev/null 2>&1 || rc=$?
if [ "${rc}" -eq 2 ]; then
  pass "3-invalid-sha" "a value that is not a 40-hex SHA is refused with exit 2"
else
  fail "3-invalid-sha" "an invalid SHA returned ${rc}, want 2"
fi

echo ""
echo "Results: ${PASS_COUNT} passed, ${FAIL_COUNT} failed"
[ "${FAIL_COUNT}" -eq 0 ]
