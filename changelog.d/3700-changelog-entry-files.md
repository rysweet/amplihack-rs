### Change-log entries are one file per pull request

#### Changed

- Each pull request writes its change-log entry as a file of its own,
  `changelog.d/<issue>-<a few words>.md`, instead of a `## [Unreleased]`
  section at the top of `CHANGELOG.md`. Two open pull requests no longer
  change the same lines, so a merge to `main` does not make the others
  conflict in `CHANGELOG.md`. `CONTRIBUTING.md` describes the file.
- The `release` job runs `scripts/release-changelog.sh X <date>` on the
  stamp commit. The script moves the entry files added since the previous
  release tag into one `## [X] - <date>` section of `CHANGELOG.md` and
  removes them. The tag holds the result; `main` keeps its entry files, and
  the released sections of `CHANGELOG.md` are unchanged. Without a previous
  release tag, or a merge base with it, the script moves no entry and the
  release goes on. Any file name under `changelog.d/` that ends in `.md` is
  an entry. An entry it cannot move, such as an empty file, and any other
  new file or directory there stay in `changelog.d/`, and the other entries
  are moved. An entry an earlier release had is not moved again, even if it
  changed since. Each such case other than an unchanged earlier entry, and
  a release with no entry to move, is one warning on the release run's
  summary. Before the stamp commit, `scripts/release-check-staged.sh`
  refuses any staged change other than the manifests, the change log and
  the removal of a moved entry, and it stops the release when git cannot
  list the staged files.
- The entries that were under `[Unreleased]` are in
  `changelog.d/3700-entries-written-before-entry-files.md`, so the first
  release that follows carries them in its section.
  ([#3700](https://github.com/rysweet/amplihack-rs/issues/3700))
