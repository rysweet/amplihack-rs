#!/usr/bin/env bash
# Behaviour test for issue #3839: the tools read `git worktree list` whole
# before they match it, so a listed worktree or branch is found under pipefail.
#
# Under `set -o pipefail`, `git worktree list --porcelain | grep -q P` can
# return 141 when grep exits at its first match while git is still writing.
# The review saw this from about 7 KB of listing. This test builds one scratch
# repository with 121 linked worktrees (a listing over 20 KB, the wanted
# entries first) and runs the real code at each tool site:
#
#   1. _amplihack_delete_run_branch (workflow_runtime_artifacts.sh) never
#      deletes a held branch, and deletes nothing when git cannot list;
#      cleanup_run_created_branches then keeps that branch in its manifest.
#   2. branch_is_checked_out_anywhere and name_is_free
#      (workflow_worktree_deconflict.sh): 0, 1 or 2, and a failure is taken.
#   3. build_worktree_listed (autodrive_build_lib.sh): 0, 1 or 2.
#
# Then it puts the old pipe back in scratch copies of the three tools and
# shows that the same positive checks miss there and never miss on the
# originals.
#
# Section 5 covers issue #3843 on the same fixture: branch_worktree_path and
# cleanup_on_failure (workflow_worktree_sweep.sh), resolve
# (workflow_worktree_deconflict.sh) and explicit (workflow_branch_name.sh)
# find the holder on every call, and exit 2, removing nothing, when git
# cannot list the worktrees. It checks only exit statuses, refs, folders,
# printed names and recorded pushes.
#
# Section 6 runs cleanup_on_failure with a working git on the same listing:
# it exits 0 and removes this run's worktree, where the old pipe exits 141.
# The tools are sourced from a path chosen at run time, and the sed scripts
# that put the old pipe back are literal shell text.
# shellcheck disable=SC1091,SC2016
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TOOLS="${REPO_ROOT}/amplifier-bundle/tools"
ITER=20

PASS_COUNT=0
FAIL_COUNT=0
pass() { printf '  PASS[%s]: %s\n' "$1" "$2"; PASS_COUNT=$((PASS_COUNT + 1)); }
fail() { printf '  FAIL[%s]: %s\n' "$1" "$2"; FAIL_COUNT=$((FAIL_COUNT + 1)); }
harness_error() { echo "HARNESS-ERROR: $*" >&2; exit 2; }
check() { if [ "$3" = "$4" ]; then pass "$1" "$2"; else fail "$1" "$2 (got $3, want $4)"; fi; }
ok() { local id="$1" msg="$2"; shift 2; if "$@"; then pass "$id" "$msg"; else fail "$id" "$msg"; fi; }

TMP="$(mktemp -d)"
trap 'rm -rf "${TMP}"' EXIT
TMP="$(cd "${TMP}" && pwd -P)"

export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid

echo "=== issue #3839: worktree listings read whole under pipefail ==="

# --- Fixture: the main worktree holds `held`; 121 linked worktrees. ---
REPO="${TMP}/repo"
ORIGIN="${TMP}/origin.git"
WTS="${TMP}/wts"
PAD="linked-worktree-with-a-long-name-so-the-listing-is-large"
git init -q --bare "${ORIGIN}" || harness_error "cannot make the bare origin"
git init -q -b held "${REPO}" || harness_error "cannot make the scratch repo"
git -C "${REPO}" commit -q --allow-empty -m base || harness_error "cannot commit"
git -C "${REPO}" remote add origin "${ORIGIN}"
git -C "${REPO}" push -q origin held || harness_error "cannot push held"
for i in $(seq 0 120); do
  n="$(printf '%03d' "${i}")"
  git -C "${REPO}" worktree add -q -b "wt-${n}-${PAD}" "${WTS}/w${n}-${PAD}" \
    || harness_error "cannot add worktree ${n}"
done
OWN="${WTS}/w000-${PAD}"
# Any push from the scratch repo is recorded here.
PUSHES="${TMP}/pushes.log"
printf '#!/bin/sh\necho push >>"%s"\n' "${PUSHES}" >"${REPO}/.git/hooks/pre-push"
chmod +x "${REPO}/.git/hooks/pre-push"

LISTING="$(git -C "${REPO}" worktree list --porcelain)" || harness_error "cannot list"
[ "${#LISTING}" -gt 20000 ] || harness_error "listing is ${#LISTING} bytes, want over 20000"
pass "fixture-size" "the listing is ${#LISTING} bytes"
first5="$(printf '%s\n' "${LISTING}" | sed -n '1,5p')"
grep -qxF "branch refs/heads/held" <<<"${first5}" || harness_error "held is not first in the listing"
grep -qxF "worktree ${OWN}" <<<"${first5}" || harness_error "the own linked worktree is not first"

# A git that fails only `worktree list` and passes every other call through.
REAL_GIT="$(command -v git)"
mkdir -p "${TMP}/shim"
cat >"${TMP}/shim/git" <<EOF
#!/usr/bin/env bash
prev=""
for a in "\$@"; do
  [ "\${prev}" = worktree ] && [ "\${a}" = list ] && exit 128
  prev="\${a}"
done
exec "${REAL_GIT}" "\$@"
EOF
chmod +x "${TMP}/shim/git"
SHIM_PATH="${TMP}/shim:${PATH}"

on_origin() { git -C "${REPO}" ls-remote --exit-code --heads origin refs/heads/held >/dev/null 2>&1; }
on_local() { git -C "${REPO}" rev-parse --verify --quiet refs/heads/held >/dev/null; }

# Each misses_* function runs ITER positive checks against the tools in $1,
# in a subshell, and prints how many missed.
misses_site1() (
  . "$1/workflow_runtime_artifacts.sh"
  m=0
  for _ in $(seq 1 "${ITER}"); do
    rc=0; _amplihack_delete_run_branch "${REPO}" held other || rc=$?
    if [ "${rc}" -ne 0 ] || ! on_origin; then
      m=$((m + 1))
      on_origin || git -C "${REPO}" push -q origin held >/dev/null 2>&1 || exit 2
    fi
  done
  echo "${m}"
)
misses_site2() (
  . "$1/workflow_worktree_deconflict.sh"
  cd "${REPO}"
  m=0
  for _ in $(seq 1 "${ITER}"); do branch_is_checked_out_anywhere held || m=$((m + 1)); done
  echo "${m}"
)
misses_site3() (
  . "$1/autodrive_build_lib.sh"
  m=0
  for _ in $(seq 1 "${ITER}"); do build_worktree_listed "${REPO}" "${OWN}" || m=$((m + 1)); done
  echo "${m}"
)

# --- 1. _amplihack_delete_run_branch ---
m="$(misses_site1 "${TOOLS}")" || harness_error "site 1 run failed"
check "1-held" "a held branch is kept on ${ITER} of ${ITER} calls" "${m}" 0
both_refs() { on_origin && on_local; }
ok "1-refs" "held is still on origin and local" both_refs
# A branch no worktree holds, pushed, so a delete under the shim would show.
git -C "${REPO}" branch -q free-one held
git -C "${REPO}" push -q origin free-one; : >"${PUSHES}"
rc="$(
  . "${TOOLS}/workflow_runtime_artifacts.sh"
  PATH="${SHIM_PATH}"
  r=0; _amplihack_delete_run_branch "${REPO}" free-one other || r=$?
  echo "${r}"
)"
check "1-shim-rc" "a failed listing gives 2" "${rc}" 2
check "1-shim-push" "no push runs after a failed listing" "$(wc -l <"${PUSHES}" | tr -d ' ')" 0
free_refs() {
  git -C "${REPO}" ls-remote --exit-code --heads origin refs/heads/free-one >/dev/null 2>&1 \
    && git -C "${REPO}" rev-parse --verify --quiet refs/heads/free-one >/dev/null
}
ok "1-shim-refs" "the branch is still on origin and local" free_refs
# cleanup_run_created_branches keeps a branch it could not judge in the
# manifest, so a later finalization tries it again.
manifest_has() { [ -f "${MANIFEST}" ] && grep -qxF "$1" "${MANIFEST}"; }
MANIFEST="$(
  . "${TOOLS}/workflow_runtime_artifacts.sh"
  AMPLIHACK_RECIPE_RUN_ID=issue-3839 record_run_created_branch "${REPO}" free-one
  AMPLIHACK_RECIPE_RUN_ID=issue-3839 _amplihack_run_branch_manifest "${REPO}"
)" || harness_error "cannot record free-one in the manifest"
manifest_has free-one || harness_error "free-one is not in the manifest"
: >"${PUSHES}"
(
  . "${TOOLS}/workflow_runtime_artifacts.sh"
  PATH="${SHIM_PATH}"
  AMPLIHACK_RECIPE_RUN_ID=issue-3839 cleanup_run_created_branches "${REPO}" other
) 2>/dev/null || harness_error "cleanup_run_created_branches failed under the shim"
check "1-cleanup-shim-push" "no push runs when the cleanup cannot list" "$(wc -l <"${PUSHES}" | tr -d ' ')" 0
ok "1-cleanup-shim-refs" "the branch is still on origin and local" free_refs
ok "1-cleanup-shim-manifest" "the branch stays in the manifest" manifest_has free-one
(
  . "${TOOLS}/workflow_runtime_artifacts.sh"
  AMPLIHACK_RECIPE_RUN_ID=issue-3839 cleanup_run_created_branches "${REPO}" other
) || harness_error "cleanup_run_created_branches failed"
ok "1-cleanup-deleted" "a later cleanup deletes the branch on origin and local" eval '! free_refs'
ok "1-cleanup-manifest-gone" "the manifest is removed once no branch remains" [ ! -e "${MANIFEST}" ]

# --- 2. branch_is_checked_out_anywhere and name_is_free ---
m="$(misses_site2 "${TOOLS}")" || harness_error "site 2 run failed"
check "2-held" "held reads as checked out on ${ITER} of ${ITER} calls" "${m}" 0
(
  . "${TOOLS}/workflow_worktree_deconflict.sh"
  cd "${REPO}"
  set +e
  branch_is_checked_out_anywhere nobody-holds-this; echo "free $?"
  PATH="${SHIM_PATH}"
  branch_is_checked_out_anywhere held; echo "shim $?"
  name_is_free nobody-holds-this >/dev/null 2>&1; echo "nif-shim $?"
) >"${TMP}/site2.out"
check "2-free" "a branch no worktree holds gives 1" "$(sed -n 's/^free //p' "${TMP}/site2.out")" 1
check "2-shim" "a failed listing gives 2" "$(sed -n 's/^shim //p' "${TMP}/site2.out")" 2
check "2-nif-shim" "name_is_free after a failed listing is non-zero" "$(sed -n 's/^nif-shim //p' "${TMP}/site2.out")" 1

# --- 3. build_worktree_listed ---
m="$(misses_site3 "${TOOLS}")" || harness_error "site 3 run failed"
check "3-listed" "the own linked worktree is listed on ${ITER} of ${ITER} calls" "${m}" 0
mkdir -p "${TMP}/not-a-worktree"
rc="$( . "${TOOLS}/autodrive_build_lib.sh"; r=0; build_worktree_listed "${REPO}" "${TMP}/not-a-worktree" || r=$?; echo "${r}")"
check "3-unlisted" "an unlisted directory gives 1" "${rc}" 1
rc="$( . "${TOOLS}/autodrive_build_lib.sh"; PATH="${SHIM_PATH}"; r=0; build_worktree_listed "${REPO}" "${OWN}" || r=$?; echo "${r}")"
check "3-shim" "a failed listing gives 2" "${rc}" 2

# --- 4. The old pipe, put back in scratch copies, misses. ---
OLD="$(mktemp -d "${TMP}/old.XXXXXX")"
for f in workflow_runtime_artifacts.sh workflow_worktree_deconflict.sh autodrive_build_lib.sh \
         autodrive_goal_lib.sh workflow_gh_retry.sh; do
  cp "${TOOLS}/${f}" "${OLD}/${f}"
done
sed -i.bak \
  -e '/wl="$(git -C "$repo" worktree list --porcelain 2>\/dev\/null)" || {$/,/^  }$/d' \
  -e 's/^  case $.\\n."$wl".*) return 0 ;; esac$/  if git -C "$repo" worktree list --porcelain 2>\/dev\/null | grep -qxF "branch refs\/heads\/$branch"; then return 0; fi/' \
  "${OLD}/workflow_runtime_artifacts.sh"
sed -i.bak \
  -e '/wl="$(git worktree list --porcelain 2>\/dev\/null)" || return 2/d' \
  -e 's/^  grep -qxF "branch refs\/heads\/${branch}" <<<"$wl"$/  git worktree list --porcelain 2>\/dev\/null | grep -qxF "branch refs\/heads\/${branch}"/' \
  "${OLD}/workflow_worktree_deconflict.sh"
sed -i.bak \
  -e '/wl="$(git -C "$launch" worktree list --porcelain 2>\/dev\/null)" || return 2/d' \
  -e 's/^  grep -Fxq "worktree ${path}" <<<"$wl"$/  git -C "$launch" worktree list --porcelain 2>\/dev\/null | grep -Fxq "worktree ${path}"/' \
  "${OLD}/autodrive_build_lib.sh"
for f in workflow_runtime_artifacts.sh workflow_worktree_deconflict.sh autodrive_build_lib.sh; do
  ! cmp -s "${TOOLS}/${f}" "${OLD}/${f}" || harness_error "the old pipe was not put back in ${f}"
  grep -q 'worktree list --porcelain 2>/dev/null | grep -q' "${OLD}/${f}" \
    || grep -q 'worktree list --porcelain 2>/dev/null | grep -Fxq' "${OLD}/${f}" \
    || harness_error "no old pipe in the copy of ${f}"
done

for s in 1 2 3; do
  old_m="$("misses_site${s}" "${OLD}")" || harness_error "site ${s} old-copy run failed"
  new_m="$("misses_site${s}" "${TOOLS}")" || harness_error "site ${s} run failed"
  ok "4-old-${s}" "the old pipe at site ${s} missed on ${old_m} of ${ITER} calls (want 1 or more)" [ "${old_m}" -ge 1 ]
  check "4-new-${s}" "the fixed site ${s} missed on 0 of ${ITER} calls" "${new_m}" 0
done

# --- 5. Issue #3843: sweep, deconflict and branch-name tools. ---
WT0="wt-000-${PAD}"
WT1="wt-001-${PAD}"
m="$(
  . "${TOOLS}/workflow_worktree_sweep.sh"
  set -o pipefail
  m=0
  for _ in $(seq 1 "${ITER}"); do
    r=0; p="$(branch_worktree_path "${REPO}" "${WT0}")" || r=$?
    [ "${r}" -eq 0 ] && [ "${p}" = "${OWN}" ] || m=$((m + 1))
  done
  echo "${m}"
)" || harness_error "sweep lookup run failed"
check "5-sweep-found" "branch_worktree_path finds the holder on ${ITER} of ${ITER} calls" "${m}" 0
rc=0; PATH="${SHIM_PATH}" bash "${TOOLS}/workflow_worktree_sweep.sh" cleanup_on_failure "${REPO}" "${WT1}" \
  >/dev/null 2>&1 || rc=$?
check "5-sweep-shim" "cleanup_on_failure after a failed listing gives 2" "${rc}" 2
wt1_kept() { git -C "${REPO}" rev-parse --verify --quiet "refs/heads/${WT1}" >/dev/null && [ -d "${WTS}/w001-${PAD}" ]; }
ok "5-sweep-kept" "the branch and its worktree folder are kept" wt1_kept

rc=0; PATH="${SHIM_PATH}" bash "${TOOLS}/workflow_worktree_deconflict.sh" resolve "${WT0}" "${TMP}/elsewhere" "${REPO}" \
  >/dev/null 2>&1 || rc=$?
check "5-deconflict-shim" "resolve after a failed listing gives 2" "${rc}" 2
m=0
for _ in $(seq 1 "${ITER}"); do
  r=0; out="$(bash "${TOOLS}/workflow_worktree_deconflict.sh" resolve "${WT0}" "${TMP}/elsewhere" "${REPO}" 2>/dev/null)" || r=$?
  [ "${r}" -eq 0 ] && [ -n "${out}" ] && [ "${out}" != "${WT0}" ] || m=$((m + 1))
done
check "5-deconflict-found" "resolve renames past the foreign holder on ${ITER} of ${ITER} calls" "${m}" 0

branch_name() { TASK_DESCRIPTION="Branch: ${WT0}" bash "${TOOLS}/workflow_branch_name.sh" explicit --repo-path "${REPO}" --main-repo "${REPO}" >/dev/null 2>&1; }
m=0
for _ in $(seq 1 "${ITER}"); do r=0; branch_name || r=$?; [ "${r}" -eq 3 ] || m=$((m + 1)); done
check "5-branch-name-found" "explicit finds the holder (exit 3) on ${ITER} of ${ITER} calls" "${m}" 0
rc=0; PATH="${SHIM_PATH}" branch_name || rc=$?
check "5-branch-name-shim" "explicit after a failed listing gives 2" "${rc}" 2

# --- 6. cleanup_on_failure with a working git on the large listing. ---
# The holder of WT0 moves under the managed worktrees/ folder and keeps its
# place near the start of the listing. The fixed tool exits 0 and removes that
# worktree and its branch. The old pipe, put back in a scratch copy, makes the
# tool end with git's status 141 there, before it archives or removes anything.
MANAGED="${REPO}/worktrees/w000-${PAD}"
mkdir -p "${REPO}/worktrees"
place_wt0() {
  local top
  top="$(git -C "${REPO}" worktree list --porcelain | sed -n '1,8p')" || harness_error "cannot list"
  grep -qxF "worktree ${MANAGED}" <<<"${top}" || harness_error "the managed worktree is not near the start"
  grep -qxF "branch refs/heads/${WT0}" <<<"${top}" || harness_error "${WT0} is not near the start"
}
git -C "${REPO}" worktree move "${OWN}" "${MANAGED}" || harness_error "cannot move the own worktree"
place_wt0
OLD_SWEEP="$(mktemp -d "${TMP}/old-sweep.XXXXXX")"
cp "${TOOLS}/workflow_worktree_sweep.sh" "${OLD_SWEEP}/workflow_worktree_sweep.sh"
cat >"${OLD_SWEEP}/old-lookup" <<'EOF'
    path="$(git -C "$repo" worktree list --porcelain 2>/dev/null | awk -v b="refs/heads/${branch}" '
        $1=="worktree" { wt=$2 }
        $1=="branch" && $2==b { print wt; exit }
    ')"
EOF
sed -i.bak -e '/^    path="$(branch_worktree_path "$repo" "$branch")" || rc=\$?$/{' \
  -e "r ${OLD_SWEEP}/old-lookup" -e 'd' -e '}' "${OLD_SWEEP}/workflow_worktree_sweep.sh"
grep -q 'worktree list --porcelain 2>/dev/null | awk' "${OLD_SWEEP}/workflow_worktree_sweep.sh" \
  || harness_error "no old pipe in the copy of workflow_worktree_sweep.sh"
sweep_cleanup() {
  AMPLIHACK_WORKTREE_BASE_REF=held bash "$1/workflow_worktree_sweep.sh" cleanup_on_failure "${REPO}" "${WT0}" >/dev/null 2>&1
}
wt0_present() { git -C "${REPO}" rev-parse --verify --quiet "refs/heads/${WT0}" >/dev/null && [ -d "${MANAGED}" ]; }
# A run of the old copy that is not cut off removes the worktree, so it is put
# back in the same place before the next run.
old_141=0
for _ in $(seq 1 "${ITER}"); do
  r=0; sweep_cleanup "${OLD_SWEEP}" || r=$?
  if [ "${r}" -eq 141 ]; then old_141=1; break; fi
  if ! wt0_present; then
    git -C "${REPO}" worktree add -q -B "${WT0}" "${MANAGED}" held || harness_error "cannot put ${WT0} back"
    place_wt0
  fi
done
check "6-old-141" "the old pipe makes cleanup_on_failure exit 141 within ${ITER} calls" "${old_141}" 1
ok "6-old-kept" "the old pipe left the branch and its worktree in place" wt0_present
rc=0; sweep_cleanup "${TOOLS}" || rc=$?
check "6-sweep-rc" "cleanup_on_failure with a working git gives 0" "${rc}" 0
ok "6-sweep-removed" "the worktree folder and its branch are removed" eval '! git -C "${REPO}" rev-parse --verify --quiet "refs/heads/${WT0}" >/dev/null && [ ! -e "${MANAGED}" ]'
ok "6-sweep-unlisted" "git no longer lists the worktree" eval '! git -C "${REPO}" worktree list --porcelain | grep -qxF "worktree ${MANAGED}"'

echo ""
echo "Results: ${PASS_COUNT} passed, ${FAIL_COUNT} failed"
[ "${FAIL_COUNT}" -eq 0 ]
