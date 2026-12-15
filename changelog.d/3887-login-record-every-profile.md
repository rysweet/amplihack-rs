### Watch every stored profile's login

#### Fixed

- The rotate ledger's `login_files` record and `lost_login` list now hold
  one entry for every stored profile up to the rotator's profile limit of
  256, in place of 64. A login past the old cap that loses its OAuth tokens
  outside amplihack now gives the `login changed outside amplihack` ALERT.
- Profiles still past the cap are kept in the ledger's new
  `login_files_left_out` field. The `skip: login file record:` line names
  them and is written once when that set changes, in place of a line with
  their count at every cycle. The field is left out of the ledger written
  for older readers.
- The rotate state file limit is worked out from the size of each
  per-profile field at its cap, and is now 512 KiB in place of 64 KiB. The
  `amplihack-utils` ledger reader accepts up to 1 MiB, and the limit-resume
  reader reads up to the rotator's own limit. Readers built before this
  change refuse a ledger larger than 64 KiB
  ([#3887](https://github.com/rysweet/amplihack-rs/issues/3887)).
