#!/usr/bin/env bash
# Refuse a stamp commit that would hold more than the release job means it to
# (issue #3700). Usage, from the repository root of the checkout, once the
# release job has staged its changes: bash scripts/release-check-staged.sh
#
# A staged change to Cargo.toml, Cargo.lock, package.json or CHANGELOG.md is
# allowed, and so is the removal of a file under changelog.d/, which is what
# scripts/release-changelog.sh stages for each entry it moves. Any other staged
# change, under changelog.d/ or elsewhere, is named in an ::error:: line. The
# removals under changelog.d/ are left out of the listing, where git would
# print a name holding a quote, a backslash or a control character in quotes.
# Exit: 0 only allowed changes are staged; 1 another change is staged, or the
# staged changes cannot be listed.
set -eu
# One listing outside changelog.d/ and one inside it, joined by && so that a
# failure of either fails the assignment: bash clears set -e inside $( ), and
# a substitution's status is that of its last command.
if ! STAGED=$(git diff --cached --name-only -- . ':(exclude)changelog.d' &&
    git diff --cached --name-only --diff-filter=d -- changelog.d); then
    echo "::error::cannot list the staged files, so the stamp commit is refused"
    exit 1
fi
while IFS= read -r path; do
    case $path in
        "" | Cargo.toml | Cargo.lock | package.json | CHANGELOG.md) ;;
        *)
            echo "::error::unexpected staged file ${path}; only the three manifests, the change log and the removal of the entries moved into it may be committed"
            exit 1
            ;;
    esac
done <<<"$STAGED"
