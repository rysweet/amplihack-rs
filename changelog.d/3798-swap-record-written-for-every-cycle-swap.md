### Every rotator swap writes its swap record

#### Fixed

- A rotate cycle that swaps onto a plan login without a finite measured
  reading, for example one whose Fable week is at 100%, now writes
  `swap.json`. The record had been skipped with `swap record not written:
  <login> has no finite measured reading`, so the limit-resume and
  move-resume hooks never saw the move. The record holds the login's known
  session figure and all-models week, and 100 for each unknown figure. The
  model's limit is listed in `no_room_models`, and `rotator_plan_move` is
  set for a move between two plan logins. A target with full figures is
  recorded as before
  ([#3798](https://github.com/rysweet/amplihack-rs/issues/3798)).
