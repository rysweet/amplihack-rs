### A missing program or a rejected sign-in hands a recipe step to its stand-in

The pinned recipe runner moves to v0.8.8 ([#4249](https://github.com/rysweet/amplihack-rs/issues/4249)).

- A step with `stand_ins` goes to its next entry when `amplihack` reports that the launch was turned away: exit status 83 together with the `amplihack.launch.turned_away` line. This now includes a program that is not installed and a rejected sign-in. A client's own exit status 83, without that line, does not by itself hand the step over.
- The step record gives the launcher's reason for each stand-in, with the kind of the limit and its reset where known.
- A recipe without `stand_ins` runs as before.
