# Compatibility

This document is a promise. It is short because a promise that needs a page of
conditions is a wish, and it is published because the evidence for it is
unambiguous.

Rob Pike, itemising what Go got right, put the spec first and compatibility
second: *"Given what a dramatic, documented effect that made on Go's uptake, I
find it puzzling that most other projects have resisted doing this."* The Crystal
team reported the same shape from the other side: *"We received numerous comments
from people willing to use the language in production during all these years, but
only after we could make a promise of not breaking it from one day to the next."*
The two languages in the comparison set without a promise — V and Zig — are the
two that never crossed into daily-driver use.

Flint is `0.x`. Semver gives 0.y.z one meaning: **anything may change at any
time.** That is the honest number for a language with one user, and this document
says what will be true inside it.

## What will not change before 1.0

These are the rules the whole representation rests on. Changing any of them
invalidates every program, every gate, and every port, so a change to one of them
is a 1.0 and not a 0.x.

| Rule | Why it is load-bearing |
|---|---|
| Every value is one machine word, and a string is a byte string | the emitter, the layout, and all 48 bridge symbols assume it |
| Values are immutable; a counted loop's counter is the only mutation, and a `while` adds none, since assignment is still absent | it is why there is no collector and no reference count. The one exception that will arrive is a counted-loop accumulator in Clojure's `transient` shape, and it arrives as a capacity-carrying block rather than as assignment |
| A program that runs has no operating system under it | the KVM gate and every port depend on it |
| `flint_rt_` is the runtime bridge, and its table is fixed by the compiler | a second implementation reads the table, not the source |
| A trap reports and exits 134; it is never a wrapped value | 6 of the corpus's 17 trapping programs carry the trap line in their expected answer |

## What may change, and is expected to

Anything else. Two were named here and have landed, so they are measured rather
than promised:

- **A counted-loop accumulator**, as `transient(T)`. Locally mutable in the one
  place the language allows, and frozen into an ordinary block by the call that
  consumes it. Ordinary `let` bindings, records, and blocks stay immutable and
  there is no assignment expression. `scripts/arena-check.py` prices it: a build
  of 600 costs 35,600 bytes of the arena, where `block_append` cannot reach 600
  at all, and the corpus's assembly did not move.
- **A typed volatile word at a fixed address**, as `volatile`. One register at
  one address the compiler holds on a closed list, and nothing else: no pointer,
  no cast, no general raw memory. `scripts/device-volatile-check.sh` gates both
  halves, a hosted trap and a guest that reads and writes the register.

Each was added as a hatch rather than a change, because the evidence for that shape
was measured and the evidence for the alternative was not: Clojure's transients
are O(1) in and O(1) out, support *"the same code structure"* as the functional
code they replace, and *"are not persistent. Thus you cannot accidentally leak a
transient."*

## What a break looks like, when one comes

Before 1.0 a break is announced in the commit that makes it, with the rule that
changed and the reason. After 1.0 a break is a major version. The version number
is the last thing this project has left to give, and it is not spent early.

Kong et al. 2024, 381 npm projects: 95.4% of real breaking changes appear in the
documentation, but **~19% cannot be detected by regression testing.** That
fraction is the reason the seven ports are gated byte-for-byte against their
TypeScript originals rather than against stored answers — a behavioural break
that no unit test catches is precisely the kind a port gate catches.

## The one thing this does not promise

Stability of the *schedule* is not stability of the *language*. The corpus, the
gates, and the example set grow and change freely. What does not change without a
major version is whether a program that compiles today compiles tomorrow, and
whether a program that prints bytes today prints the same bytes tomorrow.