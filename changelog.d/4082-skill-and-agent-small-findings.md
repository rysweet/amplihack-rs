### Mend small findings in skills and agents

#### Changed

- Skills no longer tell a session to remove containers, volumes, images, folders,
  caches or cloud resources that it selected by a filter, a pattern or a prune.

#### Fixed

- The agentic-workflow worked example prints its typed result without `jq`, and
  checks for its urgent issue before it files one again.
- The `qa-team` `test-student` scenario runs in a new folder and removes it.
- The clean-up step of the `smart-execute-routing` recipe removes the
  workstreams file of its own run only.
- The XPIA agent and its configuration reference no longer promise a log
  ([#4082](https://github.com/rysweet/amplihack-rs/issues/4082)).
