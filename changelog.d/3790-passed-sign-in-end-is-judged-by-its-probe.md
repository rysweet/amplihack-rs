### A login past its sign-in end is judged by its usage probe

#### Fixed

- The rotator no longer treats a sign-in end in the past as within
  `--sign-in-end-margin`. A plan login past its reported `loginExpiresAt`
  whose usage probe still answers can be the swap target, judged by its
  readings, and the rotate log gets one line for each such end. A login
  whose probe fails is still no target, and its margin ALERT stands
  ([#3790](https://github.com/rysweet/amplihack-rs/issues/3790)).
- An end time that has passed is read again from `claude auth status` once,
  so a renewed sign-in is seen in the same cycle. When that read fails, the
  end time is kept and shown with the cause, as
  `<end> (read again: <cause>)`.
- `profile switch` to a login past its end goes ahead when the login
  answers a usage probe, or has a reading taken after the end, and exits
  non-zero with the reason, changing nothing, when it does not. A
  switch to a login whose end is ahead and within the margin switches
  and, once the swap has succeeded, writes a warning.
