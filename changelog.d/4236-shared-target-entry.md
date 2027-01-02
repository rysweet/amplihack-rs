### Rotation keeps a usable target after a limit event

With `--shared-live-dir`, if another rotator takes the chosen login and the
replacement still needs an entry call, the rotator can use the original
target in the same cycle. It still checks that the target is eligible and
fresh. When a missing call causes a stay, the log names the login and the
missing check.

Fixes [#4236](https://github.com/rysweet/amplihack-rs/issues/4236).
