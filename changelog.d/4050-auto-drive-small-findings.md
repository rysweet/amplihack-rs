### Mend small findings in the auto-drive tools and recipes

#### Changed

- `merge-ready` posts its readiness report as one pull request comment, updated
  in place, and the description keeps what changed and why.
- A minor Crusty finding is recorded as `minor:<round>:<id>`, and the grouped
  follow-up issue lists it as `<round>.<id>`.
- Markdown and reStructuredText count as documentation only under `docs/`, at
  the repository root, or when named `README` or `CHANGELOG`.

#### Fixed

- The pre-review baseline, the round record and the verdict step use the run's
  own repository and record path, not inherited variables.
- An unrecognised review decision goes to a person, the squash body bound
  counts code points, and an unreadable outcome ledger is reported
  ([#4050](https://github.com/rysweet/amplihack-rs/issues/4050)).
