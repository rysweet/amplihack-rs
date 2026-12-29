### Recipe recovery writes and Linux Codex steps

The pinned recipe runner moves to v0.8.3 ([#4147](https://github.com/rysweet/amplihack-rs/issues/4147)).

- The runner writes the recovery tree only when its contents change. The recovery report lists only completions that were discarded.
- On Linux, a process name containing invalid UTF-8 no longer causes unrelated Codex steps to fail.
