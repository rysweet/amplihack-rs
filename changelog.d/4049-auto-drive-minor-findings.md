### Mend the minor findings in the auto-drive tools

#### Changed

- A required check tied to an app counts only check runs from that app.
- `classify` keeps up to 1,000 characters of a finding's evidence and marks a
  cut. The cut falls between words, or inside a long run of characters.
- Any non-blank text is accepted as a task id. A number is still 1 to 10 digits
  and not zero.

#### Fixed

- The CI wait looks at the required checks when their list can be read, unless
  the decision sets `args.required: false`.
- A cancelled required check stops the auto-drive merge request, and
  `amplihack pr watch-and-merge` counts a cancelled or timed-out check as
  failed.
- A check that has passed or failed, while its status is still unfinished, no
  longer holds up the auto-drive merge request or `amplihack pr watch-and-merge`
  ([#4090](https://github.com/rysweet/amplihack-rs/issues/4090)).
- `amplihack pr watch-and-merge` asks `gh pr checks` for `link`; the field it
  asked for before, `detailsUrl`, is refused by `gh`.
- An issue title is never invisible and carries no text direction marks, and a
  long finding id with its round name is accepted when findings are grouped
  ([#4049](https://github.com/rysweet/amplihack-rs/issues/4049)).
