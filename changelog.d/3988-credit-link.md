### Swap onto the credit fallback while a session runs on its folder

#### Added

- `amplihack profile rotate` and `amplihack profile switch` can move the host
  onto the named credit fallback while a session runs on that profile's
  folder. The fallback's login moves to the host path as before, and its
  folder keeps a recorded link to it, so both sessions read one file. A
  renewal in the profile's folder is put back at the host the next cycle, the
  host file is renewed ahead of Claude's own window, and a move away gives
  the login back to its folder
  ([#3988](https://github.com/rysweet/amplihack-rs/issues/3988)).

#### Fixed

- While the link stands, a change to the host login made outside the
  rotator, such as a host-side `/login` to another account or hand-change
  handling recording another profile live, stops the cycle with an ALERT
  that names the link, instead of leaving the session on the fallback's
  folder signed in to that other login.
- The renewal ahead checks again, once it holds the sign-in locks, that the
  link still stands, so it never sends a refresh token that a renewal in the
  profile's folder has already spent.
