#!/usr/bin/env bash
# Run from the checkout root. Only an explicit false should skip a CI step.
# Keep this portable to the macOS runners' Bash 3.2.
set -uo pipefail

report() {
  printf 'build=%s\ninstall=%s\nrust=%s\nshell=%s\ntest=%s\nrelease=%s\n' \
    "$build" "$install" "$rust" "$shell" "$test" "$release"
}

full() {
  echo "changed-files: every job does its full work: $1" >&2
  build=true install=true rust=true shell=true test=true release=true
  report
  exit 0
}

fetch_base() {
  [[ $base =~ ^[0-9a-fA-F]{40}$ ]] || full "missing or invalid $description"
  git fetch --no-tags --depth=1 origin "$base" 2>/dev/null || full "cannot fetch $description"
}

case "${GITHUB_EVENT_NAME:-}" in
  pull_request)
    git rev-parse --verify -q HEAD^2 >/dev/null || full 'checkout is not a merge commit'
    base=$(git rev-parse --verify -q HEAD^1) || full 'cannot read first parent'
    description='base of the pull request'
    ;;
  merge_group)
    base=${MERGE_GROUP_BASE:-}
    description='merge group base'
    fetch_base
    ;;
  push)
    [[ ${GITHUB_REF:-} == refs/heads/main ]] || full 'push outside main'
    description='last successful CI run on main'
    # Cancelled runs leave the base unchanged. A scheduled run can start
    # before a successful run and fail after it, so check its update time.
    # shellcheck disable=SC2016 # $runs and $green are jq variables.
    base=$(gh api "repos/${GITHUB_REPOSITORY:-}/actions/workflows/ci.yml/runs?branch=main&status=completed&per_page=100" --jq '
      [.workflow_runs[] | select(.head_branch == "main" and (.event | IN("push", "schedule", "workflow_dispatch")))] as $runs
      | ($runs | map(select(.conclusion == "success")) | max_by(.created_at)) as $green
      | if $green == null then "none"
        elif any($runs[]; (.conclusion | IN("success", "cancelled") | not) and .updated_at >= $green.created_at) then "red"
        else $green.head_sha end' 2>/dev/null) || full 'cannot read CI history'
    case "$base" in
      none) full 'no successful CI run on main' ;;
      red) full 'CI failed since the last successful run on main' ;;
    esac
    fetch_base
    ;;
  workflow_run)
    # The stamped child differs from main even when only documents changed.
    tag=$(git tag --sort=-version:refname 2>/dev/null |
      awk '/^v[0-9]+\.[0-9]+\.[0-9]+$/ && !found { print; found=1 }') || full 'cannot list tags'
    [[ -n $tag ]] || full 'no release tag'
    base=$(git merge-base HEAD "refs/tags/$tag" 2>/dev/null) || full 'no common release ancestor'
    description="common ancestor with $tag"
    ;;
  *) full 'event requires a full run' ;;
esac

files=$(mktemp 2>/dev/null) || full 'cannot create temporary file'
trap 'rm -f "$files"' EXIT
git diff -z --name-only --no-renames "$base" HEAD > "$files" 2>/dev/null || full 'cannot read changed files'

# A script absent from the workflow may be a helper of either job. Use
# index() for literal matches, passing the path without awk escape processing.
script_jobs() {
  FILE="$1" awk '
    /^  [a-zA-Z0-9_-]+:/ { job=$1 }
    index($0, ENVIRON["FILE"]) {
      named=1
      if (job == "cross-compile:") build=1
      if (job == "install-smoke:") install=1
    }
    END {
      if (!named || build) print "build"
      if (!named || install) print "install"
    }
  ' .github/workflows/ci.yml 2>/dev/null
}

build=false install=false rust=false shell=false test=false release=false
count=0
while IFS= read -r -d '' path; do
  count=$((count + 1))
  # In a case pattern * also matches slashes. Only root Markdown is
  # documentation by extension alone.
  case "$path" in
    */*) ;;
    *.md) continue ;;
  esac
  case "$path" in
    docs/claude/*|amplifier-bundle/*|.claude-plugin/*|skills/*|npm/*|package.json|pyproject.toml|uvx/*)
      install=true shell=true test=true release=true
      if [[ $path == amplifier-bundle/tools/statusline.sh ]]; then build=true; fi
      ;;
    docs/*|changelog.d/*|mkdocs.yml|LICENSE|crates/*/README.md|bins/*/README.md) ;;
    # Rust tests that the macOS check compiles, also from outside its crates.
    crates/*/tests/*|crates/*_tests/*|crates/*_tests.rs|crates/*/tests.rs|crates/*/tests_*.rs|\
    tests/support/*.rs|tests/integration/recipe_step_body.rs|tests/golden/*.rs|\
    bins/amplihack-hooks/tests/support/compiled_reflection_fixture.rs)
      build=true rust=true test=true ;;
    tests/golden/*) test=true ;;
    bins/*/tests/*|tests/*.rs)
      rust=true test=true ;;
    .github/workflows/ci.yml|.github/actions/*|.github/scripts/changed-files.sh)
      build=true install=true rust=true shell=true test=true ;;
    .github/scripts/*|scripts/*|tests/*)
      shell=true test=true
      jobs=$(script_jobs "$path") || full 'cannot read CI steps'
      if [[ $jobs == *build* ]]; then build=true; fi
      if [[ $jobs == *install* ]]; then install=true; fi
      case "$path" in
        scripts/check-proofs.sh|.github/scripts/sccache-*|.github/scripts/test-sccache-bin.sh) rust=true ;;
      esac
      ;;
    .github/*|.gitignore|.pre-commit-config.yaml|.amplihack-artifact-allowlist|rustfmt.toml|\
    tsconfig.json|agents/*|examples/*|observability/*|prompts/*|.pm/*)
      shell=true test=true
      if [[ $path == rustfmt.toml ]]; then rust=true; fi
      ;;
    crates/*|bins/*|Cargo.toml|Cargo.lock|rust-toolchain.toml|.cargo/*)
      build=true install=true rust=true test=true release=true ;;
    *) build=true install=true rust=true shell=true test=true release=true ;;
  esac
done < "$files"
echo "changed-files: $count files changed since $base, $description" >&2
report
