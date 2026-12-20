# Flint

A language with TypeScript-shaped syntax that compiles ahead of time to
freestanding x86-64 machine code with no operating system and no libc under it.
**Its specification is a test**: every rule in `docs/SPEC.md` is a program that
compiles and prints the bytes the spec claims, and `scripts/spec-check.py` runs
all 29 of them on every commit. A rule that stops holding fails a gate instead of
quietly becoming false, which is the one thing no other language's spec does.

Files use the `.fl` extension. The compatibility promise is
`docs/COMPATIBILITY.md`; it is a promise, not a wish.

Status: 158 commits, 293 tests, 34 gates, 100 programs. Seven programs are ported
from other repositories and gated byte-for-byte against their originals on Linux
and on bare KVM. One bare-metal scheduler bootstraps with no OS and is gated the
same way.

## The design in one paragraph

A statically typed, immutable-by-default, total language with algebraic data types and
explicit effects. Every binding has a concrete type. No escape hatches exist, so the
type checker cannot lie. Values cannot be `null`. Errors are values. Conditions are
booleans, never truthy values. The compiler emits a freestanding ELF for x86-64 with a
custom linker script, a bump allocator, and a serial console. A small KVM launcher
boots that ELF on this machine and captures its output.

## The quirk list, and what removes each one

| Quirk | Removed by | Enforced in |
|---|---|---|
| `any`, `as`, `!` | No escape hatches exist in the language | Checker |
| Implicit `any` | Every binding has a declared or inferred concrete type | Checker |
| Bivariant method parameters | Function types are strictly contravariant | Checker |
| Mutable covariance, `string[]` to `(string \| number)[]` | Arrays are readonly by default, covariant only when immutable | Checker |
| Excess property holes | Exact record types, no width subtyping | Checker |
| `obj[k]` claims `T` when the key may be absent | No index signatures. Use `Map<K, V>` or tagged records | Checker and stdlib |
| `Object.keys` returns `string[]` | Typed key sets | Stdlib |
| `null` and `undefined` | `Option<T>` with no null inhabitant | Checker and stdlib |
| `NaN`, `-0`, implicit coercion, truthiness | Checked integer overflow, explicit floats, booleans only in conditions | Checker |
| Prototype chain, `this`, getters and setters | No inheritance, no `this`, pure records | Checker |
| Sparse arrays, `for..in`, `delete`, `eval` | Not in the language | Parser |
| Exceptions | `Result` and `Effect`, errors are values | Checker |
| Ambient globals | Explicit imports, explicit effect context | Checker |
| `skipLibCheck` leakage | We write the stdlib, and it has no ambient declarations | Build |

## Value semantics and the memory model follow from each other

If every value is immutable and there is no mutable reference to create a cycle, then
reference counting is unnecessary and a garbage collector is unnecessary. Allocation
becomes a bump pointer inside an arena, and freeing becomes dropping the arena. That
single decision removes the whole class of use-after-free and leak bugs.

See `docs/memory-models.md` for the measured behavior of each model.

## Build stages, each with a check that can fail

1. **Lexer and parser for a tiny core.** Integers, booleans, arithmetic, variables,
   functions, records. Check: 20 expressions produce expected values.
2. **Type checker with no escape hatches.** Records, tagged unions, `Option`, `Result`,
   exhaustiveness ending in `never`, integer overflow errors. Check: a negative test
   file fails with a named error code for every banned construct.
3. **Freestanding runtime.** Bump allocator, arenas, serial port output at `0x3f8`,
   raw Linux syscalls for the userspace test mode. Check: the binary links with
   `-nostdlib` and no undefined symbols.
4. **Native code generation.** Start by emitting C and compiling with
   `clang --target=x86_64-unknown-none -ffreestanding -nostdlib`. Check: the same 20
   expressions produce the same values as the parser stage.
5. **Bare metal boot.** Custom linker script, `_start` entry, KVM launcher on
   `/dev/kvm`. Check: the image boots, prints to serial, and the launcher captures the
   output.
6. **Real program.** Port one module from an existing TypeScript project. Check: the
   outputs match the original on the same inputs.

## Decisions, all settled

| Decision | Choice | Reasoning |
|---|---|---|
| Compiler structure | chibicc structure, rewritten | Its x86-64 code generator is the part worth reusing. Its C grammar is not. |
| Host language | Rust | Already installed. Memory safety while the compiler itself is written. |
| Memory model | Arena allocation, immutable values | No cycles are possible, so no collector and no reference counting are needed at all. |
| Mutation | One counted-loop accumulator, and no assignment | The measured wall is 722 items: `block_append` answers a new block, so building `n` elements allocates `1 + 2 + ... + n` words. A capacity-carrying accumulator is Clojure's `transient` shape, and one owner freezes it into an ordinary block. |
| Raw memory | A guest-only typed volatile word at an approved address | The port bridge reaches port-mapped devices and not a memory-mapped register. One allowlisted 64-bit MMIO register leaves a physical address un-nameable by the program. |
| Syntax | TypeScript-like | Familiar tokens, sound semantics, and the shape names its meaning. |
| Bare-metal test rig | KVM loader reading the guest serial port | `/dev/kvm` is available, so QEMU is not needed. |

## Progress

Slices 1 to 4 are done: the syntax layer, the type checker, the freestanding
runtime, and the x86-64 code generator.

```
flint-lexer     ~655 lines   tokens with position and named errors
flint-syntax    ~2177 lines  AST, parser, and canonical printer
flint-check     ~3235 lines  type universe, diagnostic codes, checker
flint-rt        ~3078 lines  arena, serial console, guest entry point, C ABI bridge
flint-codegen   ~5254 lines  x86-64 emitter, record layouts, codegen errors
flintc          ~772 lines   driver, plus CLI integration tests
```

293 tests pass, `cargo clippy --workspace --all-targets` answers with nothing at
all -- zero warnings, not a clean exit code over eight of them -- and
`cargo run --bin flintc -- --check examples/hello.fl` prints nothing and exits 0.

A Flint program runs as a native binary:

```
cargo run --quiet --bin flintc -- examples/codegen/if_chain.fl --run
```

42 example pairs under `examples/bare` and `examples/codegen` each pair a program with its exact
expected stdout bytes. `scripts/codegen-check.sh` builds and runs every pair
and compares them byte for byte and status for status.

A program that runs out of numbers, or stack, exits 134 with a message rather
than wrapping silently:

```
$ flintc examples/codegen/overflow_add.fl --run
before=1
flint: integer overflow
$ echo $?
134
```

Every prologue checks the stack against a floor the entry point sets, so a
program that recurses too deep reports exhaustion instead of walking off the
stack. The hosted build uses the guest capacity, so `--run` and the machine
answer the same question.

`scripts/freestanding-check.sh` reruns the runtime gate in one command:

```
PASS cargo build -p flint-rt --target x86_64-unknown-none
PASS every referenced symbol is defined in the archive
PASS _start is defined
PASS flint_main is defined
PASS ld links the archive into a freestanding ELF
PASS the ELF has no dynamic interpreter
PASS the ELF entry point is 0x400160
```

The checker has 33 named codes, each one a `E_SNAKE_CASE` string that tests and
editors match on. `crates/flint-check/tests/negative.rs` holds one row per
banned or wrong construct, and each row names the code the rule demands plus the
position the rule points at. The positions come from the rule, not from what the
checker happens to print.

Two rules worth naming. There is no `Any` type and no error-recovery type in the
type universe, so the checker cannot fall back to something that always matches.
A failed check returns `Never`, which absorbs into every position without
producing a cascade of follow-on errors.

```
cargo run --bin flintc -- examples/hello.fl
```

The parser accepts `let`, `type` aliases, `fn` declarations, records, `if` and
`else if`, calls, field access, arithmetic, comparisons, and equality. Function
types may leave out parameter names, so `(int, bool) => string` spells a
function type. There is no assignment expression, because Flint values are
immutable. Every failure carries a line and a column. A bug that a test caught
during slice 1: `==` was not in the operator table, only `=` was, so `n == 0`
silently stopped parsing at `n`.

## What a Flint program does with no operating system

`scripts/boot-check.sh` builds a guest image from `examples/codegen/if_chain.fl`,
boots it in a KVM virtual machine, and reads the guest serial port:

```
PASS 42 example pairs boot byte for byte and status for status
PASS the booted image has no dynamic interpreter
PASS a never returning recursion is stopped by the stack guard at 134
```

A Flint program now runs on this machine with no libc, no operating system, and
no JavaScript engine anywhere in the path. The loader answers the serial line
status register and captures the exit port, and nothing else stands between the
program and the machine.

A program also reads. The same serial port runs both ways: the guest writes its
console through it and reads its input from it, and `flint-kvm --input PATH`
puts bytes on it before the guest starts. The host reads file descriptor zero.
Every example that has a `.input` file is fed the same bytes on both machines,
and `boot-check.sh` compares each against the bytes it prints.

```
$ printf 'flint\nreads\n' | flintc examples/codegen/read_input.fl --run
first_length=5
first_was:
flint
next_byte=114
byte_after=101
reading the rest:
lines_left=1

$ flint-kvm --input examples/codegen/read_input.input read_input.elf
first_length=5
...
```

A byte answers minus one when no byte ever arrived, which is how a program tells
an empty line from a zero byte, and how a guest with nobody typing finishes
instead of hanging.

The gate that made this real was not the link. It was the boot, and it failed in
three places that only the boot could find: the assembler read escape sequences
and mangled a literal backslash, the loader captured a baud divisor as output,
and a variadic ioctl call that left the third register undefined made the kernel
refuse the run.

## What the port proved

The last slice ported a real TypeScript module and measured it. The GSTIN
validator in /home/anas/Projects/gst-validator/src/gst.js checks a fifteen
character tax identifier with a checksum over a character set. The port lives at
`examples/ported/gstin.fl`, and `scripts/port-check.sh` runs all of it:

```
PASS the port prints the same bytes the module prints
PASS the port prints the same bytes on the machine with no OS
PASS the workspace tests pass with the port in place
```

The same eighteen inputs go to the module in Node, to the port on Linux, and to
the port booted under KVM. All three agree byte for byte.

## Slice 5 is done, and what was left open

The module is ported and the gates pass. What the port left open is the shape of
the language it revealed: an `if` statement needs its own semicolon when another
statement follows, and the language has no string comparison, so a port that
compares characters compares byte codes. Both are recorded in docs/PLAN.md.

## Equality, now answered for values that can answer it

Two aggregates had no comparison at all, so the compiler refused them. Both now
answer, and the answer is honest:

```
$ flintc examples/codegen/record_eq.fl --run
equal_points=1
one_field_differs=0
nested_record_equal=1
string_field_equal=1
not_equal_on_equal=0
```

Strings compare byte for byte. Records compare field by field, following a
descriptor in read-only memory, so a record of any depth compares without the
emitter walking it inline. The one aggregate left with no comparison is the
option, whose holding a comparison cannot read, and which no program can build
yet.

## How to run it

The language's rules are defined in `docs/SPEC.md`, which
`scripts/spec-check.py` executes. The language is described in
`docs/LANGUAGE.md`, and
`crates/flintc/tests/language.rs` checks every claim in it by running code, so
the document cannot drift from the compiler.

```
cargo test --workspace
cargo clippy --workspace --all-targets
scripts/freestanding-check.sh
scripts/codegen-check.sh
scripts/boot-check.sh
scripts/port-check.sh
cargo run --bin flintc -- examples/hello.fl
cargo run --bin flintc -- examples/codegen/if_chain.fl --run
```

## Sources

`docs/research.md` lists every source, what was fetched, and when.

## Design examples

`examples/design/` holds five programs that each exercise one decision, and a
prelude they share. Each one is runnable with
`flintc examples/design/<name>.fl --run`.

| Program | Decision it exercises |
|---|---|
| `pairs.fl` | Absence is a value. A lookup returns a record whose tag comes first |
| `truthiness.fl` | A condition must be a bool. Every comparison is written out |
| `arena.fl` | Nothing is freed, because nothing needs to be |
| `errors.fl` | A failure travels in the return type |
| `device.fl` | A device register is a name, and the register is the device's |

## The three documents that are not the language

| Document | What it commits to |
|---|---|
| `docs/SPEC.md` | the normative rules, each one executed by a gate |
| `docs/COMPATIBILITY.md` | what will not change before 1.0, and what a break looks like |
| `docs/CONTINUITY.md` | the licence, the fork right, and what happens if the author stops |

Five more documents sit beside them and are not the language:
`docs/LANGUAGE.md` is the reference a reader programs from, `docs/PLAN.md` is
what is still open and what it cost, `docs/memory-models.md` is the measurement
that picked the arena, and `docs/io-contract.md` is the byte-level port contract.

## Stress corpus

`examples/stress/` holds programs that combine features rather than exercise
one at a time, and a driver runs each one twice, once on Linux and once booted
with no OS, and requires the two to agree. Two of these programs found real
compiler bugs, both fixed with a regression test each.

| Program | What it combines |
|---|---|
| `arith.fl` | Every arithmetic operator at negative and boundary values, against a C oracle |
| `nest.fl` | Records three deep, comparisons at each depth, a global read inside a call |
| `edges.fl` | Empty strings, single bytes, calls reading globals from different callers |
| `fnfield.fl` | Function-typed fields, called directly and through a function |
| `wide.fl` | Ten fields of two kinds, equality at every offset |
| `checker.fl` | Fifteen type errors, each of which must be refused with a named code |
| `guards.fl` | A 1,000-deep recursion, which the stack floor stops |

## Loops

`for i in from..to { body }` is the one place the language lets anything change.
The counter is a compiler-controlled word inside the loop's own frame; the
program cannot name it or write it. Both bounds are read once, before the first
pass, and because no binding can be reassigned, the body cannot move them.

```
$ flintc examples/stress/loopn.fl --run          # 5000000 passes
last=97

$ flintc examples/stress/recn.fl --run            # 681 frames of recursion
flint: the stack is exhausted
```

Five million passes on one frame, where 681 frames of recursion trap. The loop
carries a new code path: labels, a cursor slot, a limit read, and the body
inline. No recursion, so the count is not bounded by the stack.

The measured stack depth is 680 frames for a function that holds one parameter,
which is 32 KiB divided by 40 bytes, less the frames `flint_main` and the
program's own `main` take first.

## Lists and trees

A record may name itself, which is how a list and a tree are written. The
declaration is cut at the self-reference rather than unfolded, so a walk goes as
deep as the program goes and no further.

```flint
type Cell = { head: int, tail: [Cell] };

fn cons(v: int, rest: [Cell]): [Cell] {
  return [{ head: v, tail: rest }];
}

fn count(xs: [Cell]): int {
  if flint_rt_block_len(xs) == 0 { return 0; };
  return 1 + count(xs[0].tail);
}

let three = cons(1, cons(2, cons(3, [])));
count(three);            // 3
three[0].tail[0].head;   // 2
```

Before this, a recursive declaration was refused with a diagnostic comparing two
unfoldings of one type against each other, and the language could not build a
linked structure of any kind. The self-reference now names the declaration, and
a declaration joins itself at the position it names.

A branch takes the other shape: `type Node = { v: int, next: Option(Node) }`.

```
$ flintc examples/codegen/list.fl --run          # 10 cells, and a tree of 31
count=10
...
t1_nodes=31
t1_sum=496
t1_depth=5
t1_leaves=16
```

## Field order

A record's fields are matched by name and laid out in name order. A comparison
reads one descriptor and applies each offset to both blocks, so two values of
one type hold their fields at the same offsets however either was written. Two
declarations of one field set are the same type and hold their fields alike,
which was not true while the emitter kept the declared order: the two values
held the same fields at different offsets, a field read agreed, and `==` said
they differed.

## Option and match

Absence is a value. `None` carries nothing, `Some(v)` carries one value, and the
payload is reached only through `Some`, so a program cannot read what is not
there.

```
$ flintc examples/stress/option.fl --run
present=41
absent=-1
is_some=1
is_some_absent=0
pair_a=2

$ flintc examples/stress/optcmp.fl --run
same_value=1
different_value=0
absent_eq_absent=1
record_payload_eq=1
```

Two options compare by their tag, then by their payload, and a record payload
compares field by field, so nested values compare correctly rather than being
called unequal because two copies live at two addresses.

## Strings

A string holds its bytes and its length. Three primitives read it and two build
from it. Adding two strings allocates a third in the arena, and ordering compares
byte by byte.

```
$ flintc examples/stress/strcat.fl --run
hello world
len_joined=11
len_parts=10
lt_prefix=1        gt_prefix=1
le_equal=1         ge_equal=1
concat_equals_itself=1
```

## Blocks

A block holds one value per slot, and it holds how many. Both travel together,
so a reader checks a bound and a comparison compares values rather than
addresses.

```flint
let xs: [int] = [10, 20, 30];
show("first", xs[0]);        // 10
show("last", xs[2]);         // 30
xs == [10, 20, 30]           // true
xs[3]                        // flint: index out of range
```

```
$ flintc examples/stress/arrays.fl --run
len=4      first=10    last=40
equal_by_value=1         differs_by_one=0
```

A block is a pair in the arena: the values first, then the count. An index is
checked against the count before the read, so a program that walks too far
reports the index instead of reading whatever follows the arena.

`scripts/stress-check.sh` runs every stress program on the host and boots it on
the guest, and the two must agree byte for byte and status for status. A program
that stops working is a run failure, not a test someone forgot to write.

## Record spread

A record literal names the record its unnamed fields come from, and the result
is a new block. The base is untouched, because a spread allocates rather than
rebinds.

```flint
let base: Opts = { out: "a.pdf", format: 1, margin: "10mm" };
let wider: Opts = { ..base, out: "b.pdf" };     // a new record

$ flintc examples/stress/spread.fl --run
a.pdf          format=1
b.pdf          format=1     landscape=0
10mm
c.pdf          20mm
a.pdf          10mm         <- the base, untouched
```

This is the construct that makes a function which returns a changed record
cheap to write. Without it every handler writes out all seventeen fields of the
record it rebuilds, and the language has no assignment to spare the typing.

## The ports

Five programs are gated against the TypeScript originals they port, and each
oracle runs on the machine that owns the original rather than being stored here.

| Port | Original | Cases | Gate |
|---|---|---|---|
| `examples/ported/gstin.fl` | the GSTIN validator | 18 | `scripts/port-check.sh` |
| `examples/ported/args.fl` | `letterpress/src/args.ts`, the CLI parser | 61 | `scripts/port-args-check.sh` |
| `examples/ported/normalize.fl` | `phonescout/src/core/normalize.ts` | 25 | `scripts/port-normalize-check.sh` |
| `examples/ported/soc.fl` | `phonescout/src/knowledge/soc.ts` | 26 | `scripts/port-soc-check.sh` |
| `examples/ported/extract.fl` | `phonescout/src/core/extract.ts` | 29 | `scripts/port-extract-check.sh` |
| `examples/ported/curves.fl` | `phonescout/src/core/scoring/curves.ts` | 34 | `scripts/port-scoring-check.sh` |
| `examples/ported/blend.fl` | `phonescout/src/core/scoring/blend.ts` | 15 | `scripts/port-scoring-check.sh` |

Every one of them also answers on the machine with no operating system, and
every answer is compared, not sampled. `normalize.fl`'s guest comparison was the
last one missing, and `scripts/port-normalize-check.sh` now boots it and diffs
the guest against both the host and the original.

## The port

`examples/ported/args.fl` is a port of `letterpress/src/args.ts`, the
command-line parser for the HTML-to-PDF renderer. It answers byte for byte on
all sixty cases the original answers, on the host and on a guest with no
operating system, and `scripts/port-args-check.sh` runs both and diffs them.

The TypeScript original is the oracle. A harness imports `parseArgs`, runs the
same argument arrays the port runs, and prints one line per case in the same
shape; a case the two disagree on is a port that is wrong and not a test that
needs updating.

What the port had to work around is the report:

| The original writes | The port answers with |
|---|---|
| `opts.out = v` in twenty handlers | a record spread, so each returns a new value |
| `Map<string, Handler>` | a block of pairs and a linear lookup |
| `throw new UsageError(m)` | a `thrown` mark on the options record |
| `/^\d+$/` and the page-range rule | walks over the bytes and over the split pieces |
| `argv` as a list it rewrites | an inline value that travels beside the flag |

Three language gaps surfaced and each closed with a test: a block could not
report its own length, the runtime table could not spell a parameterized type,
and a spread reordered the base's fields, which is the third occurrence of a
layout the writer builds one way and the reader walks another.

## Keyed blocks

A keyed block is a block whose entries are records with a string key in their
first field. One operation looks a key up and one puts an entry in, and both
answer with a new block, because a block is a value and a value does not
change.

```flint
type Entry = { key: string, value: int };

let flags = flint_rt_keyed_put([], { key: "out", value: 1 });
let more = flint_rt_keyed_put(flags, { key: "format", value: 4 });
let at = flint_rt_keyed_index(more, "format");    // 1
let missing = flint_rt_keyed_index(more, "nope"); // -1
```

```
$ flintc examples/stress/keyed.fl --run
len=3        out=1       format=4
absent=-1    len_after=3  replaced=7
original=4   count=3     -4200
```

The argument parser port wrote its own lookup over twenty-four pairs. A keyed
block is that lookup, and the one place it stays honest: an insert answers with
a new block, so the block a program built earlier is still there afterwards.

## Modules

A file is a module. A file that needs another file's declarations names it, and
the named file's statements are laid out before this file's own.

```flint
use "prelude.fl";

fn twice(v: int): int { return v * 2; }

fn main(): unit {
  show("twice", twice(21));
}
main();
```

```
$ flintc examples/stress/used.fl --run
sum=21        twice=14
built from a library file
agrees=1
```

A chain of files that comes back to one it already visited is refused, because
the expansion would never end, and a file that names one that is not there is
refused with the path it could not read. A name both files declare is refused,
because two declarations of one name leave it undecided which one a call
reaches.

The runtime bridge is in scope as well, so a program does not write
`fn flint_rt_put_str(s: string): unit {}` out to call it. The signature it
answers with is the one the runtime table carries, and a program that writes
the declaration down is checked against the same table.

`examples/design/prelude.fl` is the shared file that refusal makes a contract.
It holds eight output helpers -- `nl`, `sp`, `say`, `label`, `show`, `yes`,
`show_b`, `show_f` -- and eighty-four of the ninety-eight programs in the corpus
import them. It held five until the corpus measured what it still rewrote:
thirty-one files spelled `nl` out, twenty-nine spelled `label`, twenty-seven
spelled `show` and `yes`, and one name blocked most of them. The four files
whose `show` meant something else now call their own helper `put_line` or
`put_i`, and the two that wanted a labelled bool call it `show_b`, which the
prelude already holds. `use` merges a whole file, so a shared file owns its
names and an importer spell a helper of its own only under a name the shared
file does not.

## Assertions

A program checks itself, and a message travels with the check so a failure says
what it expected rather than where it happened.

```flint
assert twice(21) == 42, "twice doubles";
assert flint_rt_str_trim("  hi  ") == "hi", "trim removes the space around";
```

```
$ flintc examples/stress/assert_suite.fl --run
every assertion held

$ flintc examples/stress/assertfail.fl --run
flint: assertion failed: one plus one is two
```

`examples/stress/assert_suite.fl` asserts the language's corners in one file,
and `assertfail.fl` asserts one thing that does not hold so the trap itself is
measured. Both run on the host and boot on the guest.

## The ports

Five programs written elsewhere, rewritten in Flint, each gated against the
original's own answers:

| Port | Original | Gate | Cases |
|---|---|---|---|
| `examples/ported/gstin.fl` | the GSTIN validator | `port-check.sh` | 18 |
| `examples/ported/args.fl` | the CLI argument parser | `port-args-check.sh` | 61 |
| `examples/ported/normalize.fl` | parts of the listing normalizer | `port-normalize-check.sh` | 25 |
| `examples/ported/soc.fl` | the system-on-chip knowledge base | `port-soc-check.sh` | 26 |
| `examples/ported/extract.fl` | the model-listing extractor | `port-extract-check.sh` | 29 |

The third one is the honest report. It covers what the language's absences leave
standing, and it names what they take away:

| The original writes | Flint |
|---|---|
| money and percentage as floating point | a word holds an integer |
| a value typed `unknown` | a field of a keyed block, or nothing |
| `new URL(url).pathname` | the path after the first slash past the host |
| eight regular expressions | byte classification |
| `Math.imul(31, h) | 0` | `flint_rt_wrap_mul`, because the language traps |

The port agrees with the original on all twenty-five cases it prints, on the
host.

## Floats

A float is a finite IEEE 754 double, and a value that does not exist traps
rather than answering.

```flint
let price = 1299.50;
let gap = price - 1200.0;          // 99.500000
let half = price / 2.0;            // 649.750000
let cheaper = price < 1300.0;      // true
```

```
$ flintc examples/stress/floats.fl --run
price=1299.500000
mrp=1499.000000
gap=199.500000
int_of=1299
cheaper=1

$ flintc examples/stress/floatovf.fl --run
flint: a float product left the finite numbers
```

Division by zero, a result that leaves the finite numbers, and a negative zero
each report rather than answer. An int and a float do not mix, so a program that
wants a price divided by a count writes `flint_rt_f_of_int(count)` down.

## Conformance

`examples/stress/conformance.fl` asserts the language's boundaries in one file,
and a failure names the invariant rather than a line of output to read.

```
$ flintc examples/stress/conformance.fl --run
every boundary held
```

The boundaries it covers: the largest and smallest word and the two sums that
leave them, division truncating toward zero from both sides, every escape a
literal carries, the empty string and the all-space one, a slice with both ends
equal and a range past the end, three levels of field access, an option beside a
record, a block of blocks, a spread of a spread, a keyed block replacing rather
than growing, integers in bases sixteen and thirty-six, and a loop at zero, one,
and fifty passes.

## A formatter

`flintc --format file.fl` writes the canonical source back, and
`flintc --fmt-check file.fl` reports whether a file already reads canonically
without writing anything.

```
$ flintc --fmt-check examples/stress/conformance.fl
$ echo $?
0

$ flintc --format examples/stress/conformance.fl
```

`scripts/fmt-check.sh` runs the check over every Flint file in the repository, so
a corpus that drifts from its own printer fails a gate rather than waiting for a
tool to read it wrong. Ninety-eight files are canonical, and the check keeps them
so.

A comment is prose a program carries, so the printer puts it back. Eleven lines of
port documentation were destroyed by a first formatter that dropped them, and the
lexer now records every comment with its position so the printer can write it
where the program wrote it.

## A session

`flintc --repl` reads lines from stdin, answers each one, and keeps everything
declared so far. The language has no mutable state, so a session is a program
that grows rather than a process that carries one: every line a declaration makes
is kept, and the next line is checked against the program those declarations
spell.

```
$ flintc --repl
let xs = [10, 20, 30];
xs[1]
20
let f = 2.5;
f * 2.0
5.000000
"a" + "b"
ab
undefined_name
E_UNKNOWN_NAME at 1:20: `undefined_name` is not declared
xs[0]
10
```

A bare expression is answered by compiling the whole program so far with one main
that prints that expression's value, so the answer is always the one the compiler
itself would give. The checker names the type of the value, and the printer calls
the runtime function that spells it: an int, a bool, a string, or a float. A unit
answers nothing.

A line the checker refuses answers with its diagnostic, counted against the line
that was typed rather than the program it sits in, and the session continues.

## A tutorial page

`examples/stress/learn.fl` is the language written as a tutorial: one annotated
program that covers the types, the expressions, the statements, and what the
grammar has no place for. `scripts/make-learn-page.py` renders it as a
learnxinyminutes-style page at `/tmp/opencode/learn-flint.html`.

```
$ python3 scripts/make-learn-page.py
$ flintc examples/stress/learn.fl --run
flint
```

The page is generated from a program that compiles and runs, so a claim in it that
stops being true fails `stress-check` rather than quietly misleading a reader. The
page highlights with the same tokenizer the language's own lexer uses.

## Formatting

The canonical printer decides where a line goes, and one rule does most of the
work: **an `if` whose arms hold values prints on one line, and an `if` whose arms
hold statements expands.** A value is not a block, so the common shape of the
language stays readable.

```flint
let sign = if n < 0 { 0 - 1; } else if n == 0 { 0; } else { 1; };   // one line
if n < 0 { return 0 - 1; };                                         // six lines
```

Re-formatting the corpus with that rule made it 146 lines shorter across 24 files.

## Formatting

Two rules decide where a line goes. A condition is bounded by parens, so an
`else if` chain reads as separate conditions. An arm that holds a value prints on
one line with no semicolon, because a value is not a statement; an arm that holds
statements expands and keeps its semicolon.

```flint
let sign = if (n < 0) { -1 } else if (n == 0) { 0 } else { 1 };   // one line
if (n < 0) { return -1; };                                        // six lines
```

A negative literal is `-1`, not a subtraction. The grammar accepts a condition
without parens, and the canonical form is the one with them.

## Strictness

`scripts/leak-check.sh` writes one probe per escape the language claims to close
and demands that the compiler refuse it or the runtime trap on it. A probe that
*runs* is a leak, and it fails the gate.

| Escape | What closes it |
|---|---|
| A `unit`, `bool`, `string`, `Option`, record, or float as an int | `E_ANNOTATION_MISMATCH` |
| Two branches of an `if` with different types | `E_BRANCH_TYPE_MISMATCH` |
| A `let` with no value | The grammar has no place for one |
| Division by zero, the minimum divided by minus one | `flint: division by zero`, `flint: integer overflow` |
| The negation of the minimum quiet integer | `flint: integer overflow` |
| A float that leaves the finite numbers, or a negative zero | `flint: a float <op> left the finite numbers` |
| An index past the end of a string or a block | `flint: index out of range` |
| A recursion that never bottoms out | `flint: the stack is exhausted` |

Twenty-two probes, none of which may run.

## Battle testing

`examples/stress/combined.fl` is one program that combines every construct at a
moderate depth: records inside options inside blocks, spreads of spreads, nested
calls, a keyed table built by recursion, a string built by concatenation, and a
loop. It asserts what it computes, and `scripts/battle-check.sh` runs it on the
host and boots it on a guest, and the two must agree byte for byte.

```
$ flintc examples/stress/combined.fl --run
deep=39        field=5      option=5     block=7
flag_len=1     nested=96    keyed=1      string=20
spread=99      spread_keeps=5
loop=0         loop=1       loop=2       done=0

$ flint-kvm image.elf   # the same fourteen lines, with no operating system
```

The bugs this project has found were never in one feature. They were in
combinations: a record holding an option, a spread inside a function, a value
named at the wrong scope. A feature tested alone answers correctly beside nothing
and wrongly beside everything, which is why the program that combines them is the
one that finds things.

The loader's release build was broken, and every gate missed it. The loader asks
the kernel for two numbers with ioctls that take no argument, and it left the
register that carries the argument undefined. The kernel refuses a request whose
argument is not null, so the release build died with `cannot read the vcpu run
buffer size`, while the debug build happened to leave that register zero and
every gate that boots a guest uses the debug build. The two calls now pass null
explicitly, and the port gate boots the guest with the release loader as well,
so the difference between the two builds cannot hide again.

A float's comparison was broken twice, and the two bugs were apart. The first
was in the answer: `<=` and `>=` folded the equal case in by comparing the left
operand against the first answer instead of against the right operand, so
`1.5 <= 1.5` answered zero. The second was in the question: the emitter read
the type of a float expression as `int`, so `(-0.5 - 10.0) < (-3.0)` compared
the bits of two numbers as integers, and `-10.5 < -3.0` answered zero. The
first bug sat in the arithmetic that built the answer, the second in the
decision about which answer to build, and a program that used one literal and
one computed value saw neither.

## The type matrix

`scripts/matrix-check.sh` probes every ordered pair of types, once each, asking
one question: can a value of the first be used where the second belongs? 210
pairs, and each probe runs on the host *and* boots on a guest.

| Result | Count |
|---|---|
| Refused at compile time | 199 |
| Ran, host and guest agreeing | 11 |

The eleven are `never`, and they are deliberate. A value whose type failed to
check must not produce a second diagnostic where it is used, and a `let`
annotation never changes which type a value holds, so a value declared `never` is
read back as the type it really holds. The probe measures that: `let x: never =
"s"` runs, and reading `x` as a string answers `s`.

What a `let` annotation cannot do, a function signature used to. `never` and
`[never]` are the shapes the runtime table spells for a word it moves without
reading, and a declaration the program itself defines was free to spell them too.
A parameter typed `never` let a caller hand a string to a body that read it as an
int, which is the same leak a `never` *return* used to carry. Both are now closed
with one rule: a signature the program writes spells the type it holds, and a
declaration of a runtime symbol keeps the wildcard because the runtime really does
move those words unread.

## Strictness

|---|---|
| Refused at compile time | 145 |
| Ran, host and guest agreeing | 11 |

The eleven are `never`, deliberate: a runtime declaration spells `never` for a
parameter the runtime moves without reading, and `[never]` for a block it only
counts. Building the matrix found a real leak that no single-feature test had
reached, because no syntax produces it: a function declaring `never` could return
a string, and the caller read it as an int.

```flint
fn lie(): never { return "actually a string"; }
let x: int = lie();        // was: accepted, and printed a string address
```

A return into a declared `never` now refuses any value that is not itself
`never`, and the bridge keeps its wildcards.

## Mutation

The language says nothing changes except a loop counter, which the program cannot
name or write. The mutation suite writes every shape an assignment could take and
demands the compiler refuse each one: `x = 1`, `r.a = 1`, `xs[0] = 1`, `x += 1`,
`x++`, a second `let` of one name, a write inside a loop body, an if arm, a match
arm, and a write to a parameter. Twenty probes, and a shell that compiles to a
no-op counts as a leak, because the program believes it changed something.

The one thing that changes is readable and not writable: the loop counter is bound
in the body's scope, so `for i in 0..3 { show(i) }` works and `i = 9` is refused.

Shadowing does not leak. A name bound inside an if arm or a match arm is gone
when the arm ends, which is the aliasing question, and it is answered by the
compiler rather than by a runtime check.

## The one thing that grows

The language says nothing changes except a loop counter, which the program cannot
name or write. The one thing that *grows* is an accumulator, and it grows the way
Clojure's transient does: created empty, filled one value at a time by a call that
spends the accumulator it was given and answers a fuller one, and frozen into an
ordinary immutable block once.

```flint
fn build(n: int, i: int, acc: transient(int)): [int] {
    if (i >= n) {
        return flint_rt_transient_freeze(acc);
    }
    return build(n, i + 1, flint_rt_transient_push(acc, i));
}
```

The accumulator never leaves the function. It travels as a parameter and is
frozen at the bottom, and the answer that comes back up is an ordinary block, so
a program that read the block read a value it cannot be changed under.

One owner, because two owners of a block under construction is the bug this hatch
must not have. The checker holds the rule: a read of an accumulator in any
position that is not a hand-off is `E_TRANSIENT_ALIASED`, a read after the
hand-off is `E_TRANSIENT_CONSUMED`, and an accumulator in a return type, a record
field, or a block element is `E_TRANSIENT_NOT_STORABLE`. The runtime holds the
second line, for a program that hands the same accumulator on twice down two
paths: a push answers a new cell and marks the one it was given spent, so the
second hand-off traps with status 134 rather than writing into another owner's
elements.

The wall this opens was measured before it was opened. `block_append` answers a
new block, so building `n` elements one at a time allocates `1 + 2 + ... + n`
words and the arena runs out at 722. An accumulator carries a capacity, so
a push that fits writes into the buffer it already has and one that does
not takes a buffer of twice the capacity and copies. A build of 600 costs
35,600 bytes of the two megabytes, where the append build traps at 722.

## The door into hardware

The language reaches for a device register through one shape, and the shape is a
name rather than a value. A program writes the literal address the compiler
holds on a closed list, holds the register under a name, writes it, and reads it
back:

```flint
let reg: volatile = flint_rt_volatile_u64(67108864);
flint_rt_volatile_write(reg, 305419896);
show("write_one", flint_rt_volatile_read(reg));
```

The register is not an int, so no position that wants one takes it, and `==` on
two registers is refused because two reads of one register are two moments
rather than two values. It cannot be stored in a function's answer, a record's
field, or a block's element, for the same reason the accumulator cannot: the
register is the device's, and a stored copy is a second name for state nobody
can say.

Every access is a fresh load or store, never folded. The emitter emits a call for
each one, the runtime answers each one, and nothing between them remembers the
answer, because a register can change while the program does not and the whole
reason a program reads one is to learn what it holds now.

A hosted build answers with a trap, not with a default: a hosted process has no
such memory, and an answer for a read that never happened is a claim about a
device nobody owns. `scripts/device-volatile-check.sh` gates both halves — the
same program traps on the host with status 134, and boots on a guest where the
two reads answer 305419896 and then 0.

## The printer's own bar

`scripts/roundtrip-check.sh` prints every Flint program in the corpus, prints the
result again, and requires the two to be identical. It then runs both and requires
them to answer the same bytes. 98 programs, and a printed copy lives beside its
original so a relative `use` path still resolves.

`scripts/adversarial-check.py` writes the text no program should write —
unterminated strings, unclosed braces, 400 nested parens, a thousand additions, a
hundred-thousand-byte string, an emoji identifier — and requires each to be
answered: refused, accepted, or trapped. A crash and a hang are the only failures.

Four more suites hunt the two bug classes this language actually has.

| Suite | Probes | What it hunts |
|---|---|---|
| `scripts/nesting-check.py` | 22 | Depth: loops, parens, calls, evaluates at every level |
| `scripts/frames-check.py` | 46 | The frame allocator against deep right-operand chains, and a while nested in each of them |
| `scripts/frame-bounds-check.py` | 97 | Every `(%rsp)` offset in every emitted frame names a word inside the frame |
| `scripts/mutation-check.py` | 20 | Every spelling of an assignment, and each is refused |
| `scripts/corpus-check.py` | 98 | Print, reparse, print; run both; the source stays canonical |
| `scripts/parse-check.py` | 37 | The expression parser's ceiling, and 21 adversarial inputs |
| `scripts/modules-check.py` | 27 | The `use` graph: cycles, missing files, duplicates, the diamond, and the order a used file's declarations arrive in |
| `scripts/safety-audit-check.py` | 56 | Every escape the language forbids, each classified refused, trapped, or silent |
| `scripts/arena-check.py` | 10 | The measured wall: a block built one element at a time holds 721 and cannot hold 722, and the accumulator holds what append cannot |
| `scripts/spec-check.py` | 29 | Every example in `docs/SPEC.md`, executed against the compiler |
| `scripts/docs-check.py` | 13 | The countable claims in the policy documents, counted from the repository |
| `scripts/device-port-check.sh` | 2 | A Flint program that programs the 8250 itself and writes `Hi` through port 1016, booted by the debug loader and by the release one |
| `scripts/device-volatile-check.sh` | 4 | A Flint program that writes a device register and reads it back, trapped on the host and booted by the loader |
| `scripts/volatile-check.py` | 3 | The device address, spelled three times in three crates, agreeing |
| `scripts/fuzz-check.sh` | 600 | Two generators, one interpreter, byte-for-byte comparison |
| `scripts/stray-check.py` | 1 | The repository root holds only what the repository says it holds |

Each exits nonzero when a probe fails, which was verified by breaking one
expectation on purpose and watching the gate report `19/22 clean`.

`scripts/fuzz-check.sh` is the only gate that writes its own programs. Two
generators build them: one over expression trees with a trap in every corner,
one over statements with loops, records, arrays, strings, `match`, and asserts.
An interpreter in Python reads the same tree with the language's own rules, and
the compiled program's bytes are compared with the interpreter's, byte for byte.
A program that traps must trap with the message the runtime prints and the
status 134. The seeds are fixed, so a disagreement is the same disagreement on
the next run and can be read.

Every generated program also carries the language features whose edges are easy
to miss: a terminating `while`, finite floats and float traps, a bounded
recursive function, a `let Some` on both the present and the absent path, a
record spread over a base record, a descending `for`, and type aliases. The
Python side models each one from the language's rules, not from the compiler's
output, so a program that prints the wrong bytes is a disagreement rather than a
second opinion.

The fuzzer was validated by breaking the compiler on purpose. A loop that read
its upper bound before its lower bound, an index check one comparison short,
and a `match` that ran the present arm's body for the absent one were each
caught inside 120 programs. The first attempt at the bound order was caught by
neither the corpus nor the hand-written gates, which is why the fuzzer exists.

The float comparisons earned their own entry in that list. The emitter folded
the equal case of `<=` and `>=` in by comparing the left operand against the
first answer instead of against the right operand, so `1.5 <= 1.5` answered
zero. The fuzzer found it because it compares two floats drawn from a small
set, and the equal pair comes up often enough: with the bug back in place, 6
of 100 programs disagreed, and with the fix in place the same 100 programs
agree.

The float arithmetic now reaches as deep as the float comparison does. A
comparison whose two operands are arithmetic once took the integer path,
because the emitter read a float expression as an int, so the comparison was
over bits and not over numbers. The generator builds such an operand now, and
with that second bug back in place 7 of 40 programs disagreed.

`scripts/stray-check.py` guards the repository root. A file there that git
does not track is either a mistake or pollution from something that ran with
this directory as its working directory, and the gate says so instead of
leaving it for a reviewer to notice. It does not remove the file: a file the
gate deletes is a file nobody looked at.

**The gates match `*-check.sh` and `*-check.py`.** The other twelve `.py` files in
`scripts/` are generators, and running them rewrites 32 programs under
`examples/` — 27 of them under `examples/codegen/` — and leaves 29 of the 97
non-canonical. An automation that walks `scripts/*.py` instead of
`scripts/*-check.py` does that and still reports a green build, because
`docs-check.py` counts the corpus and a rewritten corpus still counts.

`modules-check.py` was verified by breaking two things, because one break only
proves the message format. A `use` failure that named the file the driver was
given instead of the file that wrote the `use` failed one probe, and a `use`
that resolved against the working directory instead of the using file's
directory failed two more.

These four suites found the match-subject slot collision, the loop frame
reservation two words short, the evaluation-order break, and the 52-term ceiling
in the calculator. They ran from a scratch directory for most of the session,
which meant the evidence for every safety claim lived outside the repository.

The adversarial suite found that a thousand additions overflowed the compiler's
own stack and aborted the process with no diagnostic, which is the one outcome the
language promises never to produce. The compiler now walks on a thread with 512
MiB of its own, and two thousand additions print canonically.

## What you write is what you get

The contract has one shape: the order a program writes is the order it observes,
and a declaration spells the type it holds. `scripts/contract-check.sh` checks
both, over twelve combining constructs and three programs run twice.

| Construct | Written | Observed |
|---|---|---|
| `a + b + c` | a b c | a b c |
| `a * b` | d e | d e |
| `a - b` | f g | f g |
| `a < b` | h i | h i |
| `"s1" + "s2"` | s1 s2 | s1 s2 |
| `"c1" == "c2"` | c1 c2 | c1 c2 |
| `a + b * c` | m1 m2 m3 | m1 m2 m3 |
| `f(x, y)` | a1 a2 | a1 a2 |
| `[x, y, z]` | e1 e2 e3 | e1 e2 e3 |
| `{ p: x, q: y }` | f1 f2 | f1 f2 |
| `{ ..base, b: x, c: y }` | b1 o1 o2 | b1 o1 o2 |

A bridge call prints while it runs, which is what makes the order observable
without the language granting any side effect of its own.

The first version of this check failed eleven of twelve probes: every binary
operator observed its right operand first, and `a + b * c` observed c, b, a. A
value that waits while its other operand is built must survive the building, and
a caller-saved register cannot, so the emitter parks the left operand where the
right operand's spine -- calls included -- cannot reach it. Both operands now
wait in the order they are written, and the reservation counts both.

The left operand parks in one callee-saved register when it is not a leaf, which
is the one place a register survives another evaluation, and in frame words when
it is a leaf. The register is a scarce resource a function must give back: a
function that parks saves `%r15` at its entry and restores it at every exit,
because a caller may have one of its own waiting there across the call, and a
return written before the operation that parks is no exception.

A declaration spells the type it holds. `never` and `[never]` are the shapes the
runtime table uses for a word it moves without reading, and both accept any type
at a call. A declaration the program itself defines may not spell either, because
a parameter typed `never` let a caller hand a string to a body that read it as an
int, and the body printed the string's address as a number:

```flint
fn leak(x: never): int { let y: int = x; return y; }
let s = "a string";
leak(s);            // was: accepted, and printed 4210688
```

`E_WILDCARD_IN_USER_SIGNATURE` refuses that, and a declaration of a runtime symbol
keeps its wildcards, because the runtime really does move those words without
reading them.
