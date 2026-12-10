### pr-guide sends no diagram text to an outside site

#### Fixed

- On an Azure DevOps target that does not render mermaid natively and has
  no local `mmdc`, pr-guide keeps each diagram as its fenced mermaid
  source, or leaves it out when decorative, and says so once with the
  reason. It no longer sends diagram source to a hosted
  diagram renderer. GitHub output is unchanged.
- The `amplihack install` notices for a skipped or failed mermaid CLI
  install name no outside site
  ([#3743](https://github.com/rysweet/amplihack-rs/issues/3743)).
