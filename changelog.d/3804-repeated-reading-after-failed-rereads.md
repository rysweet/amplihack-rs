### Readings that repeat after failed live re-reads are not fresh

#### Fixed

- After a failed live re-read, for example on HTTP 429, the first accepted
  reading of the live login is decided on as before and, when it changes
  the figures, added to the series. Later readings that repeat the last
  accepted session and all-models week figures, in the same session window,
  no longer count as fresh while the login rises. They are still added to
  the series as before, and the cycle decides on the larger of the
  one-interval projection on that series and the session use projected to
  its clock from the first reading after the failures, so a repeat is never
  decided below what the series alone gives. It swaps with
  `reason=projected` when that reaches `--session-at`. The projection to
  the clock runs at the rise across the failures, from the last accepted
  reading before them to the first after them over whatever span lies
  between, or at the series rate when that is larger, so it acts at the
  default `--interval` of 600 seconds. A login that goes idle after the
  failures while the source repeats its figures is swapped the same way. A
  later changed figure, a new session window, or a series with no rise is
  decided as before. In the incident the login read 62%, five re-reads
  failed, and the usage source then answered 72% with new observation times
  for 17 cycles while the login ran into its session limit.
- After `stale live reading; re-read`, one line names the source that
  answered (`stored direct reading` or `direct re-read`), the figures it
  returned, rounded down as in the `swap` line and marked `exhausted` for a
  full reading, and the reading's observation time.
  ([#3804](https://github.com/rysweet/amplihack-rs/issues/3804))
