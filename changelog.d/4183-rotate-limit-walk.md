### Faster rotation after a live login reaches its limit

#### Fixed

- `profile rotate watch` now moves to the first plan login it confirms with
  enough room after a live limit event or a failed live read with evidence
  of no room. The `wake: swap due` line reports how many plan logins it read
  and why it stopped early. When the live login can still run, a due swap
  still compares all eligible candidates.
