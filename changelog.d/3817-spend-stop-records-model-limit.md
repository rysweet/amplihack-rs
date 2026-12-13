### A spend-limit stop on one model is recorded as a model limit on a plan login

#### Fixed

- A step running on one model, such as Fable, on a plan login that met the
  organisation's spend limit wrote a spend block on the whole login, or
  nothing at all, and no record for the model. A plan login with no
  allowance for a model reports no week for it, so the rotator saw room and
  kept the login live while every call on that model failed
  ([#3817](https://github.com/rysweet/amplihack-rs/issues/3817)).
- Such a stop, whose message names no model and states no window's reset,
  is now recorded in `model_limits` for the step's own model, with the
  #3706 record and ends, and writes no block. The rotator's #3706 rules
  then move the live login off for that model. The model is the one the
  message names, else the step's own last `--model`, resolved as the launch
  resolves it, including tier words. With no `--model`, or an id that names
  no model or more than one, the stop is handled as before.
- Credit logins, API-key profiles and logins whose kind cannot be read keep
  the spend block and wait they had before.
