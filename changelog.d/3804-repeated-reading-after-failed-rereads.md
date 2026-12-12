### Readings that repeat after failed live re-reads are not fresh

#### Fixed

- After a failed live re-read, for example on HTTP 429, a reading of the
  live login that repeats the last accepted session and all-models week
  figures, in the same session window, no longer counts as fresh while the
  series rose before the failures. It is not added to the series, and the
  cycle decides on the session use projected to its clock from that rise.
  It swaps with `reason=projected` when the projection reaches
  `--session-at`. A changed figure, a new session window, or a login that
  was idle before the failures is decided as before. The usage source had
  answered the same figure with new observation times for 17 cycles while
  the login ran into its session limit.
- After `stale live reading; re-read`, one line names the source that
  answered (`stored direct reading` or `direct re-read`), the figures it
  returned and the reading's observation time.
  ([#3804](https://github.com/rysweet/amplihack-rs/issues/3804))
