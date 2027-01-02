### `sessions` says why a linked archive folder cannot be followed

Fixes [#4248](https://github.com/rysweet/amplihack-rs/issues/4248).

#### Fixed

- With an archive folder that is a symbolic link whose target is missing,
  `sessions restore` now names the link and its target.
- With a link whose target runs through a plain file, or into a directory that
  cannot be entered, `sessions restore` and `sessions archive --apply` report
  `not a directory` or `permission denied`.
