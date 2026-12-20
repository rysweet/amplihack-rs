### Credit link: warn of a missing rotator after a one-shot rotate and after the link is replaced

#### Fixed

- The check that starts a rotator, or warns on stderr that none runs, while
  a credit link is recorded now also runs after a one-shot
  `amplihack profile rotate`, with the same autostart gates as
  `profile switch`. It is keyed on the link record, so it still fires once a
  write in the profile's folder has replaced the link. For a replaced link
  with no rotator running, `rotate status` says the put back waits for a
  running rotator and names `amplihack profile rotate start`, and a watch
  that exits while the record exists logs it
  ([#4007](https://github.com/rysweet/amplihack-rs/issues/4007)).
