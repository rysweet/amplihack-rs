### `profile usage` and `profile verify` name an expired or missing sign-in apart from the exclude list

#### Changed

- `excluded` now names the hand-made auto-switch `exclude` list only. A
  listed login whose stored access token has expired gets the `STATE`
  `sign-in expired`, in the text views and in `--json` and
  `--summary-json`, and its cell and bar-view span read
  `sign-in expired (not refreshed)` in place of
  `excluded (token expired; not refreshed)`. A listed login whose
  `claudeAiOauth` object has no access token gets `sign-in ended`, the state
  an unlisted login with the same file gets, and its cell reads
  `not signed in (no oauth token)`. Only a login file with a `claudeAiOauth`
  object, read from the file with no Keychain lookup, gives a listed login a
  sign-in state: a listed API-key profile (`{}`) and a listed login with no
  credentials file stay `excluded`. Such a row now reads
  `excluded (not probed)` and has no `not_refreshed` key, where it read
  `excluded (<cause>; not refreshed)` with that key before. The
  `not_refreshed` key stays on a listed login with a `claudeAiOauth`
  object, and the row is still never recorded, counted or raised to a
  floor, and still sorts last.
- A login that is not listed, whose row has source `direct` because its
  direct read stopped at an expired token that amplihack may not refresh in
  its directory, gets the same `sign-in expired` state and cell. A row read
  through the `claude` fallback keeps the state that read gave. Its `error` value in
  the JSON outputs is unchanged. `sign-in ended` takes precedence over
  `sign-in expired`.
- `profile verify` looks at a listed profile's login file, with no request,
  and shows `<P>: sign-in expired (not refreshed)` or
  `<P>: not signed in (no oauth token)` in place of
  `<P>: excluded (not probed)`, by the same rule. When the exclude list
  cannot be read, every profile stays `excluded (not probed)`, as in
  `profile usage`.
  The live profile's own folder is not looked at, so its line stays
  `excluded (not probed)`, and the `~/.claude` line reports its login. An
  unlisted profile whose stored token has expired shows
  `<P> -> sign-in expired (not refreshed)` in place of
  `not read (token expired)`.
- Scripts that test `state == "excluded"` no longer match a listed login
  whose stored token is expired or missing. Test for `not_refreshed`, or for
  the new states, to find those rows
  ([#3849](https://github.com/rysweet/amplihack-rs/issues/3849)).
