### `profile usage` and `profile verify` name an expired or missing sign-in apart from the exclude list

#### Changed

- `excluded` now names the hand-made auto-switch `exclude` list only. A
  listed login whose stored access token has expired gets the `STATE`
  `sign-in expired`, in the text views and in `--json` and
  `--summary-json`, and its cell and bar-view span read
  `sign-in expired (not refreshed)` in place of
  `excluded (token expired; not refreshed)`. A listed login with no OAuth
  token gets `sign-in ended`, and on Linux one with no credentials file gets
  `not_logged_in`, the states an unlisted login with the same file gets.
  Their cell reads `not signed in (<cause>)`. The `not_refreshed` key is
  unchanged, and the row is still never recorded, counted or raised to a
  floor, and still sorts last.
- A login that is not listed, whose direct read stopped at an expired token
  that amplihack may not refresh in its directory and that no fallback then
  read, gets the same `sign-in expired` state and cell. Its `error` value in
  the JSON outputs is unchanged. `sign-in ended` takes precedence over
  `sign-in expired`.
- `profile verify` looks at a listed profile's login file, with no request,
  and shows `<P>: sign-in expired (not refreshed)` or
  `<P>: not signed in (<cause>)` in place of `<P>: excluded (not probed)`.
  The live profile's own folder is not looked at, so its line stays
  `excluded (not probed)`, and the `~/.claude` line reports its login. An
  unlisted profile whose stored token has expired shows
  `<P> -> sign-in expired (not refreshed)` in place of
  `not read (token expired)`.
- Scripts that test `state == "excluded"` no longer match a listed login
  whose stored token is expired or missing. Test for `not_refreshed`, or for
  the new states, to find those rows
  ([#3849](https://github.com/rysweet/amplihack-rs/issues/3849)).
