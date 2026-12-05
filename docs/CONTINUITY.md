# Continuity

A language aimed at people who embed systems in products is a dependency they
ship. A single-maintainer language is therefore not a hobby; it is an
unquantified risk that a second user has to price, and the record of what happens
when it is left unpriced is not subtle. Bob Nystrom's Magpie, post-mortem line:
*"Magpie is very old and long-dead at this point… I'm no longer maintaining it."*

This document states what happens when the author stops, so nobody has to guess.

## Licence and fork right

The workspace is dual-licenced **MIT OR Apache-2.0**, and both `LICENSE-MIT` and
`LICENSE-APACHE` are in the repository root. Either may be chosen by a user, and
neither requires asking.

The fork right is the whole licence: any person or company may take this
repository, rename it, and ship it, with no obligation to the original author and
no obligation to contribute back. There is no contributor licence agreement, no
trademark claim on the name Flint, and no clause that makes a fork second-class.

## What "a second maintainer" means here

Merge rights on this repository are held by one person today. The commitment is
that there will be a second, with the same rights, before 1.0 — because Hare
converted exactly this risk into a structure (a `MAINTAINERS` file, per-subsystem
maintainers with push access, a `TREES` file, an opt-in RFC process, a written
BDFL role, and a code-of-conduct committee) and Zig converted it into an
institution (a 501(c)(3) paying contributors), and both work.

Until then, the honest statement is: **one gatekeeper, and no plan that survives
them disappearing without a fork.** That is the same risk every 0.x language
carries, and it is stated rather than hidden.

## Where the money goes if any appears

Zig's 2024 actuals: income $670,672.59, expenses $520,748.91, *"92% of our money
in 2024 paying contributors for their time"* at $60/hour. The intended shape here
is the same: a foundation or sponsor before 1.0, and the money pays contributors
rather than infrastructure.

Bounties are explicitly **not** the plan. Zig's own post on them: *"Bounties foster
competition at the expense of cooperation… you end up with a quickly bitrotting
artifact that is of no practical use to anybody."*

## What a user can rely on, concretely

| If this happens | Then |
|---|---|
| The author stops committing | the repository stays where it is, under the licence above, and forks freely |
| A release is tagged and never followed | the tag stays installable; `cargo build` from the tag works, and the gates in that tag pass |
| A fork appears and improves the language | it is a peer, not a derivative; there is no trademark to enforce and no CLA to honour |
| You need this in a product | MIT or Apache-2.0, your choice, with attribution and nothing else |

## Contact

The repository's issue tracker is the contact. There is no private channel and no
preferred vendor. For a language at 0.x with one user, the tracker is the honest
answer, and it is public so that the next person with the same question can read
the answer rather than ask it again.