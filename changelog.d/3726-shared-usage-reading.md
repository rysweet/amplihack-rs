### A login's kept usage reading is served to later readers

#### Changed

- `profile usage` and the rotator now serve the reading kept in
  `.usage-retry/<slot>.usage` as source `cached` when it matches the login's
  current access token, its request was at most `passive_max_age` seconds
  ago, and none of its windows has reset. Both rotator re-reads ask for a
  fresh read and always send a request. A cached row keeps its original
  request time and is not recorded again in `usage.json` or the usage
  history ([#3726](https://github.com/rysweet/amplihack-rs/issues/3726)).
- With `--spend`, a kept reading of a login with usage credits on is not
  served. The login is read directly, so its row is probed for spend as the
  flag describes. Without `--spend`, a cached credits-on row has spend
  `not_probed`, and `--raw` prints one note saying no `extra_usage` shape is
  kept.
