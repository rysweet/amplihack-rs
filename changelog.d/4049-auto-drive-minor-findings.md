### Mend the minor findings in the auto-drive tools

#### Changed

- A required check tied to an app counts only check runs from that app.
- `classify` keeps up to 1,000 characters of a finding's evidence, in whole
  words, and marks a cut.
- Any non-blank text is accepted as a task id. A number is still 1 to 10 digits
  and not zero.

#### Fixed

- A check with a conclusion and a completion time no longer holds up the
  auto-drive merge request or `amplihack pr watch-and-merge`
  ([#4090](https://github.com/rysweet/amplihack-rs/issues/4090)).
- `amplihack pr watch-and-merge` asks `gh pr checks` for `link`; the field it
  asked for before, `detailsUrl`, is refused by `gh`.
- An issue title is never invisible and carries no text direction marks, and a
  long finding id with its round name is accepted when findings are grouped
  ([#4049](https://github.com/rysweet/amplihack-rs/issues/4049)).
