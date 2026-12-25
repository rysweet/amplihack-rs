### Mend small findings in skills and agents

#### Changed

- Clean-up commands in skills for containers, volumes, images, shadow
  environments, work folders, .NET packages and Azure resources name what they
  remove. The NuGet cache clear, `azd down`, the removal of one named user's role
  assignments, the reset of the Azure CLI's state folder (now asked for first),
  and the removal by the debugger and `smart-test` of their own state and cache
  files stay.
- Skills that started every virtual machine, changed the tier of every App
  Service plan and SQL database tagged for development, or force-pushed every
  branch that matched a pattern, now name what they act on.

#### Fixed

- The agentic-workflow worked example prints its typed result without `jq`, and
  checks for its urgent issue before it files one again.
- The `qa-team` `test-student` scenario runs in a new folder and removes it.
- The `azure-admin` expired-resource script deletes only the ids it is given.
- The clean-up step of the `smart-execute-routing` recipe removes the
  workstreams file of its own run only.
- The XPIA agent and its configuration reference no longer promise a log
  ([#4082](https://github.com/rysweet/amplihack-rs/issues/4082)).
