### A refused profile switch changes nothing

#### Fixed

- A refused `amplihack profile switch <name>` no longer sets the default
  profile to `<name>`. A refusal, for example a busy state lock or a
  profile open in a running session, now leaves the default profile, the
  rotation hold, the rotate ledger and the live login as they were, and
  exits 1 with the reason. `.default` is written only after the switch has
  succeeded, with the hold and under the same lock. On macOS and other
  hosts without a readable `/proc`, `switch` to a profile that is not
  already live is refused and no longer sets the default
  ([#3732](https://github.com/rysweet/amplihack-rs/issues/3732)).
