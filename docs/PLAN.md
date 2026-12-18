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
then into a binary that segfaults.

The type checker comes second because it is the only place where the quirk list
becomes enforcement. A banned construct that still parses has to fail with a
named error code, and a banned construct that never parses is better still. The
checker is also the last stage that runs on the host, so its tests are quick.

The runtime comes third because the code generator has to emit calls into it.
The generator comes after because a hand-written x86-64 emitter is the slowest
part to debug, and by then the tree, the types, and the ABI are all fixed.

Real program porting is last, because it is the only test that a user would
recognise. Five ports exist, and a sixth port is still open.

## The stages and their gates

| # | Stage | Gate | State |
|---|---|---|---|
| 1 | Lexer, parser, AST, canonical printer | Every banned construct fails with a named code, `hello.fl` round-trips | done |
| 2 | Type checker, negative table | 293 workspace tests, 34 gates | done |
| 3 | Freestanding runtime, bump allocator, serial output | Links with `-nostdlib` and no undefined symbols | done |
| 4 | x86-64 code generator emitting assembly | The expressions from stage 1 give identical values, native | done |
| 5 | KVM loader on `/dev/kvm` | The image boots and prints to serial | done |
| 6 | Port TypeScript modules | Seven ports, each gated byte-for-byte against its original | done |
| 7 | A normative specification whose examples are executed | `scripts/spec-check.py`, 29 examples | done |
| 8 | A bare-metal program a stranger wants to run | `examples/bare/scheduler.fl`, gated host and guest | done |
| 9 | The adoption documents | Promise, continuity, spec, all counted and gated | done |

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
- There are no exceptions and no `Result` either: a failure is a trap with a
  message and a status, because there is no operating system to unwind to.
- There are no ambient globals and no library declaration file, because the
  standard library is written in Flint.
- There are two loops and neither carries an assignment. The counted loop
  reads both bounds once before the first pass, the lower bound first, and the
  `while` loop reads its condition once per pass.
- There is no raw memory. A value is one word, a string is bytes, a record is an
  arena block, and a physical address cannot be named.
- There are no generics: measured out, because they would collapse 7 of 552
  definitions in the corpus.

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
| `docs/SPEC.md` | The normative rules, each executed by `scripts/spec-check.py` |
| `examples/bare/` | The bare-metal scheduler, gated on both machines |
| `examples/ported/` | Five ports, and the generated tables they read |

## Decisions taken along the way

1. **Detection of a missing gate beats polish.** Stage 3 shipped a symbol check
   and a real link check. A symbol check alone says nothing about whether a
   linker can produce an image.
2. **A port reveals grammar the examples hid.** The generated examples put an
   `if` statement last in its block, so its trailing semicolon never appeared.
   The port puts statements after an `if`, and the parser refuses the file. The
   rule is real and the examples were lucky. A language whose grammar only the
   generated tests exercise is a grammar with untested corners.
3. **Strings live in read-only memory.** A string literal is a pointer to a
   static pointer and length pair. It allocates nothing, so a program that
   prints text needs no arena at all.
4. **One machine word per value.** Integers and booleans travel in registers.
   Records are arena blocks with fixed field offsets taken from the resolved
   type. Nothing is boxed and no tag word exists.
5. **Record fields are laid out in name order**, sorted by field name and not in
   declaration order, so two record types that name the same fields in different
   declaration orders are the same type and hold the same layout.
6. **Equality on records compares field by field**, following a descriptor in
   read-only memory, and equality on strings compares byte for byte. Both were
   refused before, because comparing two immutable copies by address would
   report equal values as unequal.
7. **The emission target is assembly text.** The driver assembles with `as` and
   links with `ld -e _start` against the `flint-rt` archive. A direct ELF emitter
   is rejected for now: it encodes x86-64 opcode tables by hand and buys nothing
   the assembler path does not already give.
8. **A stack floor guards every prologue.** The guest gets 256 KiB of static
   `.bss` stack and 224 KiB of it is a program's to use, and a program that
   recurses past the floor used to walk silently into whatever memory sat below.
   The guest and the hosted build share one capacity, so `flintc --run` answers
   the question the machine answers.
9. **Bridge signatures are checked by the type checker.** A program may declare
   a runtime symbol or call it without a declaration, and either way the
   signature is compared against the table. This replaced the follow-up the
   earlier version of this document named.
10. **Diagnostic streams are split and the split is stated, not defended.** A
    checker diagnostic goes to standard output; a parse failure, a `use`
    failure, and a codegen error go to standard error. `docs/SPEC.md` records it
    because a caller reads both, and a gate that reads one misses half the
    refusals.
11. **A gate sweeps up after itself.** A plain `--run` deletes the three files it
    wrote, and a gate that runs a hundred programs a minute filled `/tmp` with
    one hundred and ninety thousand files before anything failed. The sweep
    names what it removes rather than where it sits, because the parent of a
    temporary image is the temporary directory itself.
12. **The runtime bridge is in scope without a declaration.** The checker holds
    the table, so a program calls `flint_rt_put_str` directly, and a declaration
    is checked against the same table rather than trusted.
13. **The specification is a test.** `docs/SPEC.md` is normative and every
    example in it is executed, because a spec whose prose and implementation
    drift is a spec nobody can trust, and the one thing Flint is built to do is
    make that day impossible.
14. **One callee-saved register carries a left operand, and the price is
    counted.** A binary operation evaluates its left operand first and its right
    operand second, so the left value has to survive the right operand's spine,
    which may call out and erase every caller-saved register. The left operand
    parks in `%r15` when it is not a leaf, in frame words when it is, and an
    operation nested inside a right operand that is itself parked takes the
    frame words because the register is already holding a value. A function only
    parks when its body contains a loop or self-recursion: cold straight-line
    functions keep frame words and pay no save/restore, because one park's
    saving rarely amortizes the push/pop. The register is the only scarce thing
    in the design: a function that parks saves it at its entry, and every exit
    restores it, including a return written before the operation that parks.

    Measured on the corpus with callgrind: 62,744,110 instructions before,
    62,027,777 after, a saving of 716,333 (1.14%) for 644 static park sites,
    only 321 of which are approved for parking (the rest stay in frame words).
    ported_extract alone saves 481,058 (-0.9%) and ported_soc saves 187,129
    (-4.0%). The whole saving is the dead reload of a parked left operand; the
    peephole had already folded the right operand's reload. print.fl regresses
    268 (+5.2%) because its recursive fib parks once per call and barely breaks
    even against the push/pop — a known, small cost on a tiny program. The
    register is refused for a second live park, which the corpus asked for at
    153 dynamic executions, because a second register buys nothing measurable.

## What is still open

These are named so nobody has to find them by reading the code.

- **A counted-loop accumulator.** Landed in the shape authorized on 2026-12-14
  and no other: `transient(T)`, created empty, filled by a push that spends the
  accumulator it was given, and frozen into an ordinary block by a freeze that
  shares the elements. The single-owner rule is the checker's, because Flint has
  no linear types, and the runtime carries the second line: a push answers a new
  cell and marks the one it was given spent, so a hand-off that reached the
  runtime twice traps with `flint: the accumulator was already handed on` and
  status 134.

  Measured: `scripts/arena-check.py` proves the wall for the append build (721
  answers, 722 traps, two MiB arena) and the same sizes through the accumulator (600, 1000, and
  2000 answer). A build of 600 costs 35,600 bytes of the arena -- one cell of
  thirty-two bytes, 600 of them for the pushes, the buffers the doublings
  allocated, and the pair the freeze answers -- and a build of 1000 costs 48,400.
  `scripts/matrix-check.sh` grew from 156 to 210 pairs, all 54 of the new ones
  closed. The corpus does not move: the assembly for all 96 corpus programs that
  compile is byte for byte the same before and after.
- **A typed volatile word at a fixed address.** Landed in the shape authorized on
  2026-12-14 and no other: `volatile`, one 64-bit register, named by a literal
  address the compiler holds on a closed list. The address is `0x4000000`, the
  first byte past guest RAM, so a load or a store there reaches the kernel as
  an MMIO exit rather than a memory access, which is what lets the loader
  emulate the register.

  The register is not an int, so no position that wants one takes it. `==` and
  `!=` are refused with `E_VOLATILE_COMPARED`, because two reads of one register
  are two moments rather than two values. It cannot be a function's answer, a
  record's field, or a block's element, which is
  `E_VOLATILE_NOT_STORABLE`. An address that is not a literal on the list is
  `E_VOLATILE_ADDRESS`.

  Every access is a fresh load or store. A hosted build answers with
  `flint: a device register was reached on a machine with no device` and status
  134 rather than with a default, and a guest reads and writes the emulated
  register: `scripts/device-volatile-check.sh` boots the same program on both
  and compares what each one says.

  The loader also carries a backstop for a device it does not model, reported
  as Flint's own trap status rather than the loader's error. That path is
  measured unreachable: an address inside the device page but outside the one
  register is a silent zero page on this kernel rather than an MMIO exit, so
  no program a checked compiler can emit reaches it. The guarantee that
  matters is the checker's, and it is the one every probe above proves: an
  address outside the approved list is refused at compile time and never
  reaches a guest.
- **A sixth port.** The ports are what find the bugs the unit tests certify
  green.