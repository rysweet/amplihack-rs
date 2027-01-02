### Rotation reports an account that no profile may use

#### Fixed

- When two or more profiles are signed in to one account and none has an
  account record, `profile rotate` still leaves them all out, and now says
  so. The log, `profile rotate status` and `profile rotate --dry-run` name
  every profile left out, say that the account's room is not used on this
  host, and give the `amplihack profile login` command that ends it.
