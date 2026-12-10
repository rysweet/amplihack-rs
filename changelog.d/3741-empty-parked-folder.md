### Count a profile as parked only when a login is parked for it

#### Fixed

- An empty folder `<root>/.auto-switch.d/parked/<name>` no longer keeps a
  profile out of rotation. The rotator, `profile switch` and auto-switch now
  all count a profile as parked only when
  `parked/<name>/.credentials.json` exists. Before, the rotator skipped the
  profile as `parked` while auto-switch saw no parked login, and
  `profile switch <name>` would not move to it.
- Returning a lent folder now removes its empty `parked/<name>` folder on
  both return paths. Before, a return whose owner's login was live elsewhere
  left the folder behind. A folder that cannot be removed is reported in one
  warning line on standard error.
