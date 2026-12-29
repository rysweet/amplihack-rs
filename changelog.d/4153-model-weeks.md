### Profile rotation counts only the selected model weeks

Fixes [#4153](https://github.com/rysweet/amplihack-rs/issues/4153).

#### Fixed

- With `--models`, rotation uses the all-models week and the listed model weeks for both the live login and each target. The cycle log marks omitted weeks with `not-counted=`. List every model your sessions use to avoid landing on a login whose week for an omitted model is spent. With no list, every week still counts.
