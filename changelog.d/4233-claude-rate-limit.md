### Claude Code rate limits in recipe steps

Fixes [#4233](https://github.com/rysweet/amplihack-rs/issues/4233).

With the usage-limit wait off, both current Claude Code 429 reports give
exit status `83` and `reason=rate_limit`. A temporary server limit on a
subscription no longer marks the login full, switches profiles or records
a usage limit for recipe recovery.
