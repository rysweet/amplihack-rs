### The spend-limit line keeps the limit-resume wait

#### Fixed

- The limit-resume hook now treats Claude Code's spend-limit line
  (`You have hit your individual spend limit`, or the org's monthly spend
  limit) as a stop line. A session left at that line above an empty prompt
  is resumed at the swap, where before the re-check ended the wait as
  `moved-on` with `stop-line-absent` and sent no keys
  ([#3784](https://github.com/rysweet/amplihack-rs/issues/3784)).
- The line is matched as a whole sentence, not as the words `spend limit`,
  so a reply that mentions a spend limit stays an ordinary conversation
  turn and never gets the resume keys.
- Claude Code's per-model stop lines (`You've hit your Opus limit · resets
  5pm`, and the same for Sonnet and Fable) are stop lines too, matched as a
  whole sentence. A session left at one after an automatic continue is
  resumed at the swap, and a reply that mentions an Opus limit stays a turn.
