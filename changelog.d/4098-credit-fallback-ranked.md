### The credit fallback is ranked like any other login while its plan has room

This corrects v1.2.423, which put the login that `--credit-fallback` names last
whenever another plan login had room, so that its own plan allowance went
unused.

#### Fixed

- The login that `--credit-fallback` names is ranked like any other login while
  its plan has room, for every kind of move and in the order of the reads. It
  comes last only for credits: a move onto it that would spend credits is made
  only when no other plan login has room, and the host leaves it as soon as one
  has, as in v1.2.422
  ([#4098](https://github.com/rysweet/amplihack-rs/issues/4098)).
- A host on the fallback while its plan has room stays and leaves by the
  ordinary rules. The swap reason `credit-fallback-out` of v1.2.423 is gone
  ([#4098](https://github.com/rysweet/amplihack-rs/issues/4098)).
- With that rule gone, a failed read of another login, or one with too little
  room for a move, no longer decides whether the host may move onto a fallback
  with plan room ([#4092](https://github.com/rysweet/amplihack-rs/issues/4092)).
- The rotate log says `credit fallback <name> taken on its own plan room` for a
  move onto it while its plan has room, and still never says `not taken` in a
  cycle that moves onto it
  ([#4098](https://github.com/rysweet/amplihack-rs/issues/4098)).
