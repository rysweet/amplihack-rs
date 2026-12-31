### CI selects work by changed files

Documentation changes alone run the checks that read documents and skip
release builds and installation. All seven required checks still report.
Auto Release skips a new version when the installed files and program have
not changed since the last release tag.
