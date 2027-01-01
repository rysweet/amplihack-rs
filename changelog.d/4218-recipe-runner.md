### Recipe steps name their program, go back, and run a command afterwards

The pinned recipe runner moves to v0.8.7 ([#4218](https://github.com/rysweet/amplihack-rs/issues/4218)).

- A recipe step can name its program with `agent_binary` and its `stand_ins`, send the run back with `return_to`, and run a command with `after`.
- A step is no longer started again five times because its transcript holds `429` or `reset in` ([#4208](https://github.com/rysweet/amplihack-rs/issues/4208)).
- With the usage-limit wait off, `amplihack gemini` does not start Gemini again after a stop that is a usage limit; a capacity shortage that states no reset is still started again.
