### A missing program after a client ran gives an ordinary launch error

#### Fixed

- If the executable disappears during a Claude or Codex account switch or
  before Gemini starts again, the step exits with status 1 and no
  turned-away line. A program missing from the start still gives status 83.
- Codex account notices start on their own line even when the client left
  its last line unfinished.
