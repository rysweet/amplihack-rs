#!/usr/bin/env bash
# Exercise real diffs against a local origin and simulated CI runs.
set -euo pipefail
script=$(cd "$(dirname "$0")" && pwd)/changed-files.sh
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
export GITHUB_REPOSITORY=example/project GITHUB_REF=refs/heads/main
export HOME="$root" PATH="$root:$PATH" GIT_CONFIG_NOSYSTEM=1
# A caller's GIT_CONFIG_GLOBAL would otherwise receive the writes below.
export GIT_CONFIG_GLOBAL="$root/gitconfig"
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX
git config --global user.name fixture
git config --global user.email fixture@example.invalid

cat > "$root/gh" <<'GH'
#!/usr/bin/env bash
set -eu
[[ $1 == api && $2 == 'repos/example/project/actions/workflows/ci.yml/runs?branch=main&status=completed&per_page=100' && $3 == --jq ]]
jq -r "$4" "$HOME/runs.json"
GH
chmod +x "$root/gh"

# A git whose diff fails, for the one case that puts it on PATH.
mkdir "$root/nodiff"
cat > "$root/nodiff/git" <<GIT
#!/usr/bin/env bash
[[ \$1 != diff ]] || exit 128
exec "$(command -v git)" "\$@"
GIT
chmod +x "$root/nodiff/git"

commit_files() {
  local path
  for path in "$@"; do
    mkdir -p "$(dirname "$path")"
    echo change >> "$path"
  done
  git add -A
  git commit -qm change
}

fixture() {
  local dir
  dir=$(mktemp -d "$root/case.XXXXXX")
  git init -q -b main "$dir/origin"
  cd "$dir/origin"
  mkdir -p .github/workflows
  cat > .github/workflows/ci.yml <<'YAML'
jobs:
  check:
    steps:
      - run: scripts/check.sh
      - run: scripts/check-proofs.sh
      - run: .github/scripts/sccache-cache.sh
      - run: .github/scripts/test-sccache-bin.sh
  cross-compile:
    steps:
      - run: tests/build.sh
  install-smoke:
    steps:
      - run: tests/install.sh
YAML
  commit_files crates/a/src/lib.rs
  base=$(git rev-parse HEAD)
  git clone -q --shared . "$dir/repo"
  cd "$dir/repo"
}

# "full" requires a fallback reason as well as all six outputs.
expect() {
  local event=$1 work=$2 key value reason
  export GITHUB_EVENT_NAME=$event
  if ! bash "$script" > "$root/out" 2> "$root/err"; then
    cat "$root/err" >&2
    exit 1
  fi
  if [[ $work == full ]]; then
    work=$all
    reason='^changed-files: every job does its full work: .+'
  else
    reason="^changed-files: [0-9]+ files changed since $base, .+"
  fi
  if [[ $(wc -l < "$root/err") != 1 ]] || ! grep -Eq "$reason" "$root/err"; then
    cat "$root/err" >&2
    exit 1
  fi
  for key in build install rust shell test release; do
    value=false
    if [[ " $work " == *" $key "* ]]; then value=true; fi
    echo "$key=$value"
  done > "$root/want"
  diff -u "$root/want" "$root/out"
  echo "ok - $event $work ($(cat "$root/err"))"
}

pr() {
  local work=$1
  shift
  printf 'testing %s\n' "$*"
  fixture
  git checkout -qb topic
  commit_files "$@"
  git checkout -q main
  git merge -q --no-ff -m merge topic
  expect pull_request "$work"
}

all='build install rust shell test release'
program='build install rust test release'
bundle='install shell test release'
pr '' docs/guide.md
pr '' README.md changelog.d/x.md crates/a/README.md bins/b/README.md mkdocs.yml LICENSE
pr 'build rust test' docs/guide.md crates/a/src/x_tests.rs
pr 'build rust test' crates/a/tests/example.rs
pr 'build rust test' tests/support/example.rs
pr 'build rust test' tests/integration/recipe_step_body.rs
pr 'build rust test' tests/golden/run_golden.rs
pr 'build rust test' bins/amplihack-hooks/tests/support/compiled_reflection_fixture.rs
pr 'rust test' tests/integration/example.rs
pr 'rust test' bins/b/tests/example.rs
pr "$bundle" amplifier-bundle/recipes/example.yaml
pr "$bundle" docs/claude/commands/x.md
pr "build $bundle" amplifier-bundle/tools/statusline.sh
pr "$program" crates/a/src/lib.rs
pr "$program" crates/a/src/trace_to_test.rs
pr "$program" Cargo.lock
pr 'build install rust shell test' .github/workflows/ci.yml
pr 'build install rust shell test' .github/scripts/changed-files.sh
pr 'shell test' .github/workflows/other.yml
pr 'shell test' examples/example.md
pr 'shell test' scripts/check.sh
pr 'rust shell test' scripts/check-proofs.sh
pr 'rust shell test' .github/scripts/sccache-cache.sh
pr 'rust shell test' .github/scripts/test-sccache-bin.sh
pr 'rust shell test' rustfmt.toml
pr 'build install rust shell test' .github/actions/example/action.yml
pr 'build shell test' tests/build.sh
pr 'install shell test' tests/install.sh
pr 'build install shell test' scripts/helper.sh
pr test tests/golden/x.json
pr "$all" claude-plugin/x
pr "$all" unknown
pr "$all" unknown/file.md
pr '' 'docs/a b' $'docs/a\nb' 'docs/café.md'
pr "$program" $'crates/a/src/a b\ncafé.rs'

fixture
git checkout -qb topic
mkdir docs
git mv crates/a/src/lib.rs docs/guide.md
git commit -qm move
git checkout -q main
git merge -q --no-ff -m merge topic
expect pull_request "$program"

fixture
expect pull_request full
commit_files docs/x
export MERGE_GROUP_BASE="$base"
expect merge_group ''
PATH="$root/nodiff:$PATH" expect merge_group full
grep -q 'cannot read changed files' "$root/err"
missing=$(git hash-object --stdin </dev/null)
export MERGE_GROUP_BASE="$missing"
expect merge_group full
export MERGE_GROUP_BASE=''
expect merge_group full
expect schedule full
expect workflow_dispatch full
GITHUB_REF=refs/tags/v2.0.0 expect push full

# Dates need only sort in chronological order for the API query.
run() {
  printf '{"head_branch":"main","event":"%s","conclusion":"%s","created_at":"%s","updated_at":"%s","head_sha":"%s"}' \
    "$1" "$2" "$3" "$4" "$5"
}
runs() {
  printf '{"workflow_runs":[%s]}\n' "$1" > "$root/runs.json"
}
green=$(run push success 2 3 "$base")
expect push full # no response file
runs ''
expect push full
runs "$(run push success 2 3 invalid)"
expect push full
runs "$(run push success 2 3 "$missing")"
expect push full
runs "$green"
expect push ''
runs "$green,$(run push failure 4 5 "$base")"
expect push full
runs "$green,$(run push timed_out 4 5 "$base")"
expect push full
runs "$green,$(run schedule failure 0 1 "$base")"
expect push ''
runs "$green,$(run schedule failure 1 4 "$base")"
expect push full
runs "$green,$(run pull_request failure 4 5 "$base")"
expect push ''
commit_files crates/a/src/lib.rs
runs "$(run push cancelled 4 5 "$(git rev-parse HEAD)"),$green"
commit_files docs/y
expect push "$program"

fixture
expect workflow_run full
git tag v1.2.9
commit_files crates/a/src/lib.rs
base=$(git rev-parse HEAD)
git checkout -qb stamp
commit_files Cargo.toml Cargo.lock package.json
git tag -a v1.2.10 -m stamp
git tag v1.2.11-rc
git checkout -q main
commit_files docs/guide.md
expect workflow_run ''
git checkout -qb bundle
commit_files amplifier-bundle/tools/tool
expect workflow_run "$bundle"
git checkout -q main
commit_files crates/a/src/lib.rs
expect workflow_run "$program"
