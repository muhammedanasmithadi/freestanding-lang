# Flint plan

This document explains what the project produces, why the stages run in this
order, and what gates each stage. Read `README.md` for the design decisions.

One document, one mode. This one is explanation. It records reasons and
constraints.

## The artifact

One file. You compile a `.fl` program with `flintc`, and the output is a
freestanding x86-64 ELF with no libc, no operating system, and no JavaScript
engine anywhere in the path.

You run it in two ways. For a hosted test you execute it as an ordinary Linux
process that makes raw syscalls. For the bare metal proof you run the KVM loader
and read the guest serial port. The second run is the only one that proves the
claim, so the KVM loader is a stage and not an optional extra.

## Why the order is this order

The syntax layer comes first because every later stage reads the tree it
produces. A wrong tree propagates into the checker, then into the code generator,
then into a binary that segfaults. Slice 1 removed that risk for one crate.

The type checker comes second because it is the only place where the quirk list
becomes enforcement. A banned construct that still parses has to fail with a
named error code, and a banned construct that never parses is better still. The
checker is also the last stage that runs on the host, so its tests are quick.

The runtime comes third because the code generator has to emit calls into it.
The generator is fifth because a hand-written x86-64 emitter is the slowest part
to debug, and by then the tree, the types, and the ABI are all fixed.

Real program porting is last, because it is the only test that a user would
recognise.

## The stages and their gates

| # | Stage | Gate | State |
|---|---|---|---|
| 1 | Lexer, parser, AST, canonical printer | 31 tests green, clippy clean, `hello.fl` round-trips | done |
| 2 | Type checker, `--check` flag, negative table | Every banned construct fails with a named code, `hello.fl` checks clean | done |
| 3 | Freestanding runtime, bump allocator, serial output | Links with `-nostdlib` and no undefined symbols | done |
| 4 | x86-64 code generator emitting assembly | The expressions from stage 1 give identical values, native | done |
| 5 | KVM loader on `/dev/kvm` | The image boots and prints to serial | done |
| 6 | Port one TypeScript module | Outputs match the original on identical inputs | done |

A stage that cannot pass its gate does not advance. That rule exists because a
compiler fails in ways a green build hides.

## What the language refuses to contain

The list below is the reason the project exists. Each item is a construct that
TypeScript or JavaScript accepts and that Flint makes impossible to write.

- `any`, `as`, and non-null assertions do not exist in the grammar.
- Method-syntax signatures do not exist, so parameter positions stay
  contravariant.
- Arrays are immutable, so there is no covariance hole to push through.
- Records are exact. A missing field, an extra field, and a wrong field type are
  three separate errors.
- Index access returns a value or it does not compile. There is no `T` for an
  absent key.
- `null` and `undefined` do not exist. `Option` carries the case.
- `NaN`, `-0`, implicit conversion, and truthiness do not exist. Conditions are
  booleans. Integers are checked for overflow.
- There are no prototypes, no `this`, no getters, and no setters.
- There are no sparse arrays, no `for..in`, no `delete`, and no `eval`.
- There are no exceptions. Errors are values in a `Result`.
- There are no ambient globals and no library declaration file, because the
  standard library is written in Flint.

Two of those items are structural rather than checked. `any` and `as` fail to
parse, so no rule has to catch them. That is the difference between a language
that forbids a construct and one that lints it.

## Where things live

| Path | Holds |
|---|---|
| `crates/flint-lexer` | Tokenizer, positions, lexer errors |
| `crates/flint-syntax` | AST, recursive descent parser, and canonical printer |
| `crates/flint-check` | Type universe, diagnostic codes, checker |
| `crates/flint-rt` | Arena, guest and host console, entry point, and the C ABI bridge |
| `crates/flint-codegen` | x86-64 emitter, from stage 4 |
| `crates/flintc` | Driver, with the assemble and link steps |
| `crates/flint-kvm` | KVM loader, booted by `scripts/boot-check.sh` |
| `examples/memdemo.c` | Memory model measurements behind `memory-models.md` |

## Decisions taken along the way

1. **Detection of a missing gate beats polish.** Stage 3 shipped a symbol check
   and a real link check. A symbol check alone says nothing about whether a
   linker can produce an image.
2. **A port reveals grammar the examples hid.** The generated examples put an
   `if` statement last in its block, so its trailing semicolon never appeared.
   The port puts statements after an `if`, and the parser refuses the file. The
   rule is real and the examples were lucky. A language whose grammar only the
   generated tests exercise is a grammar with untested corners.
3. **Strings live in read-only memory. A string literal is a pointer to a
   static pointer and length pair. It allocates nothing, so a program that
   prints text needs no arena at all.
3. **One machine word per value.** Integers and booleans travel in registers.
   Records are arena blocks with fixed field offsets taken from the resolved
   type. Nothing is boxed and no tag word exists.
4. **Equality on records compares field by field**, following a descriptor in
   read-only memory, and equality on strings compares byte for byte. Both were
   refused before, because comparing two immutable copies by address would
   report equal values as unequal. The option stays refused, because a
   comparison cannot read whether one holds a value, and no program builds one.
5. **The stage 4 emission target is assembly text.** The driver assembles with
   `as` and links with `ld -e _start` against the `flint-rt` archive. A direct
   ELF emitter is rejected for now: it encodes x86-64 opcode tables by hand and
   buys nothing the assembler path does not already give.
6. **A stack floor guards every prologue.** The guest gets 64 KiB of static
   stack, and a program that recurses past the floor used to walk silently into
   whatever memory sat below. The guest and the hosted build now share one
   capacity, so `flintc --run` answers the question the machine answers. Deep
   recursion exits 134 with a message on both.
7. **Bridge signatures are still unchecked.** A program declares the runtime
   symbols it wants by hand, so nothing yet compares a hand-written signature
   against the one the runtime exports. A signature table in the runtime,
   checked by the type checker, is the follow-up.
