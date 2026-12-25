### CI compiler caching and release provenance

CI and release builds use the verified sccache executable even if a different
copy appears first on `PATH`. Release notes identify the commit used to build
the binaries when the version tag points to a later stamp commit
([#4047](https://github.com/rysweet/amplihack-rs/issues/4047)).
