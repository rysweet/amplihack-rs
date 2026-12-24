### The credit fallback comes last, and one room figure ranks the logins

#### Changed

- **Naming a login with `--credit-fallback` now puts it last.** Before, the
  named login was ranked like any other, so the host could move onto it because
  it had the most room while other plan logins had room too. Now, while another
  plan login has room, one live in another rotator included, no move goes to the
  fallback for its own plan room, and an upgrade never does. It is still taken on
  its own plan room when no other plan login has room, or when the live login
  cannot go on and the others with room are in an organisation the move may not
  go to yet, and on credits as before
  ([#4034](https://github.com/rysweet/amplihack-rs/issues/4034)).
- A host on a fallback that still has plan room moves to another plan login with
  room once `--hold` is over, with the new reason `credit-fallback-out`. Before,
  it stayed until a threshold, a projection or an upgrade moved it
  ([#4034](https://github.com/rysweet/amplihack-rs/issues/4034)).
- A host with no `--credit-fallback` is not affected by either change
  ([#4034](https://github.com/rysweet/amplihack-rs/issues/4034)).

#### Fixed

- On a host whose `--models` setting names a model, targets rank on one room
  figure: 100 less the fullest of the session, the all-models week and the week
  of each named model. Before, weekly room was compared first, so a login with a
  few points more weekly room and a nearly spent session was taken before one
  with most of its session left. With no model named, the ranking is as before
  ([#4046](https://github.com/rysweet/amplihack-rs/issues/4046)).
- The rotate log no longer says `credit fallback <name> not taken` in a cycle
  that moves onto that login. The line names the login that has room, or says
  that the fallback is taken on its own plan room
  ([#4034](https://github.com/rysweet/amplihack-rs/issues/4034)).
