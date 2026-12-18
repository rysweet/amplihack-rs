### The rotator moves before a login runs out

Fixes [#3977](https://github.com/rysweet/amplihack-rs/issues/3977).

#### Fixed

- The projected swap now projects the week and each per-model week, as it
  projected the session, so the rotator moves before the week reading that
  a spend-limit HTTP 429 followed.
- A plan target whose window is projected to reach 99 per cent before the
  next move is passed over in every pass, the move above the week ceiling
  and the credit fallback.
- The credit fallback is taken when the live login shows room but cannot
  last to the next move and no plan login can.
- An unsupervised print-mode Claude session that gets the spend-limit 429
  hands the stop to the rotator, waits for the move and is woken by exit 2.
  This is shown on the hook side only, with a stand-in `claude`.
- A login whose listed session or week reset has passed is read afresh,
  not judged on its status-line reading.
- Logins whose kept reading has reset since are read lower week first, then
  in name order, and a sign-in end beyond `--sign-in-end-alert-days` no
  longer outranks room. With `--sign-in-end-alert-days 0` the later known
  end still ranks first, as before.
