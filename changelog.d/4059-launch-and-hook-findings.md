### Launch, plugin install and commit hook findings

#### Fixed

- A launch no longer waits for the update check. It reports the release in the
  cache, and an expired cache is refreshed by a separate process for the next
  launch (#4059, #3029).
- `plugin install` no longer copies `.git`, whose `config` can hold a token
  from the source URL. Plugins installed before this keep theirs until they
  are installed again (#4059, #1815).
- With `AMPLIHACK_DISABLE_BLARIFY=1`, a launch no longer scans the project for
  blarify (#4059, #3248).
- The commit hook's `TMPDIR` fallback no longer builds in a folder that another
  user made under the predictable name (#4059, #1851).
