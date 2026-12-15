# The Flint language

Reference. One document, one mode: this one describes the language as the
compiler implements it today, and every example can be run.

Every line below came from the compiler on 2026-11-30. Where a behavior is a
deliberate refusal, this document says so and names the error code.

## A program

A file is a module. A file that needs another file's declarations names
it, and the named file's statements are laid out before this file's own. Run
one:

```
flintc examples/demo/gst.fl --run
```

A program is a list of top-level statements. Order matters for types, because a
type alias must be declared before it is named, while a function may call one
declared later, because every signature is collected before any body is checked.

## Types

| Type | Values | Notes |
|---|---|---|
| `int` | 64-bit signed integers | Traps on overflow instead of wrapping |
| `bool` | `true`, `false` | The only type a condition may hold |
| `string` | Byte strings, UTF-8 in practice | Immutable, and no operations beyond the ones below |
| `unit` | The value of a statement that produces none | Written `unit` |
| `never` | The value of a path that cannot finish | Absorbed everywhere, which is what stops error cascades |
| `Point` style records | Named fields, each its own type | Exact, and laid out in name order |
| `(int) => bool` style functions | A function value | Named inside a `type` alias, or written bare as a parameter |

There is no `any`. There is no `null` and no `undefined`. There is no
map, no set, and no tuple.

### Records

```flint
type Point = { x: int, y: int };

let origin: Point = { x: 3, y: 4 };
let moved = { x: 0, y: 5 };
```

A record literal must name every field exactly once, with no extra field and no
missing one. Field order does not matter anywhere: a record's fields are matched
by name, and the layout follows the name order the checker and the emitter both
use, so two declarations of one field set hold their fields at the same offsets
however either spelled them. A comparison reads one descriptor and applies each
offset to both blocks, which is what the shared order buys.

A field access is a single load, and the offset comes from the type:

```flint
origin.x
```

## Bindings

```flint
let a = 1;
let b: int = 2;
```

A `let` binds once. There is no assignment, no rebinding, and no `+=`. A second
`let` of the same name in the same scope is `E_DUPLICATE_LET`. A new scope, which
a block introduces, may shadow.

## Expressions

Precedence, from loosest to tightest:

| Level | Operators |
|---|---|
| 1 | `==`, `!=`, `<`, `<=`, `>`, `>=` |
| 2 | `+`, `-` |
| 3 | `*`, `/`, `%` |
| 4 | `-x`, `!b` |
| 5 | `f(args)`, `r.field`, `(x)` |

There is no `&&` and no `||`. Writing `a && b` is a lexer error,
`unexpected character '&'`, not a rule. A program that needs short-circuit logic
writes nested `if` expressions, which forces both branches to be typed.

Every expression has a type and produces a value. `if` is an expression, so both
branches must agree on a type, and a missing `else` gives the whole expression
the type `unit`:

```flint
let sign = if n < 0 { -1; } else if n == 0 { 0; } else { 1; };
```

## Statements

| Statement | Shape |
|---|---|
| binding | `let name [: type] = expr;` |
| type alias | `type Name = type;` |
| function | `fn name(params): ret { block }` |
| counted loop | `for name in from..to { block }` |
| while loop | `while cond { block }` |
| match | `match subject { None => body, Some(name) => body }` |
| block read | `block[i]` |
| expression | `expr;` |
| return | `return expr;` |

A loop is the one place the language allows anything to change. The counter is
a compiler-controlled word inside the loop's own frame, and the program cannot
name it or write it. Both bounds are read once, before the first pass, the
lower one first, and because nothing in the language can reassign a binding,
the body cannot move them. A `for` is therefore bounded by construction: an
empty range runs zero passes and a descending range runs zero.

A `while` reads its condition once per pass, which is the whole difference from
a `for`: a device that reports readiness whenever it likes can be polled with
one. The condition is a `bool`, the body is a block in a scope of its own, and
the loop adds no way to write a binding, because what keeps values immutable is
the absence of assignment and neither loop carries one.

```
$ flintc examples/stress/loop.fl --run          # 5000 passes
last odd=4999
done 5000 passes
$ flintc examples/stress/loopn.fl --run        # 5000000 passes
last=97
```

Five million passes on one frame, where 680 frames of recursion trap.

An `if` statement needs its own semicolon when another statement follows. The
rule is real and it is the one a generated example never shows, because the
generated examples always put the `if` last:

```flint
fn val(ch: int): int {
  if ch >= 48 { if ch <= 57 { return ch - 48; } };   // the semicolon belongs to the if
  return -1;
}
```

The language holds two loops, and neither gives the program a way to write the
word it reads. A `for` is the counted one: both bounds are read once, before
the first pass, so an empty range runs zero passes and a descending range runs
none. A `while` is the polled one: its condition is read once per pass, so a
device that answers when it answers holds one. What neither loop fits is
recursion, and every function prologue checks a stack floor, so a recursion
that never bottoms out reports `flint: the stack is exhausted` and exits 134
instead of running off the stack.

## Functions

```flint
fn dist2(p: Point): int { return p.x * p.x + p.y * p.y; }
fn id(x: int): int { return x; }
let g = id;
let r = g(21);
```

A function value is a code pointer. A call through a plain name is a direct
`call`; a call through any other expression is an indirect `call *%r11`.

Six parameters fit in six registers. A seventh is
`E_CODEGEN_TOO_MANY_PARAMETERS` at compile time, never a silent spill.

## Strings

A string literal is a pointer into read-only memory at a pair holding the bytes
and the length. A string literal allocates nothing. The escapes the lexer reads
are `\n`, `\t`, `\r`, `\\`, `\"`, and `\ooo` in octal for a byte outside the
printable range.

The whole string surface, because it is small:

| Operation | Effect |
|---|---|
| `flint_rt_put_str(s)` | Write the bytes |
| `flint_rt_str_len(s)` | The byte count |
| `flint_rt_str_at(s, i)` | The byte at `i`, or a trap when `i` is out of range |
| `a + b` | A new string with the bytes of `a` and then the bytes of `b` |
| `a < b` and friends | Order two strings byte by byte, the way a dictionary sorts |

A program declares each runtime call it uses with an empty body, and the type
checker compares that declaration against the runtime itself. A wrong signature
is `E_RUNTIME_SIGNATURE_MISMATCH` and names both sides:

```
E_RUNTIME_SIGNATURE_MISMATCH 1,40: `flint_rt_str_len` declares (string) => string
                               but the runtime answers (string) => int
```

## Equality

`==` and `!=` work on `int`, `bool`, and `string`. Two strings compare byte for
byte. Two records compare field by field, following a descriptor, so a record of
any depth compares.

An option compares by its tag and then its payload, and a block compares
every value it holds, so neither is a pointer comparison. A record compared
against a non-record is still `E_CODEGEN_EQUALITY_ON_AGGREGATE`, because one
side has no fields to read.

## What the runtime traps instead of producing

| Condition | Message | Status |
|---|---|---|
| Signed overflow in `+`, `-`, `*` | `flint: integer overflow` | 134 |
| Division or remainder by zero | `flint: division by zero` | 134 |
| A recursion deeper than the floor | `flint: the stack is exhausted` | 134 |
| The negation of the minimum quiet integer | `flint: integer overflow` | 134 |

One measured number a user needs: one frame is 40 bytes for a function that
holds a parameter, so the stack a program is given carries about 3,400 frames,
and the host and the guest agree at the floor. The number is measured, not
derived, because `flint_main` and the program's own `main` take frames of their
own before the recursion starts.

The guest stack is a 256 KiB static array in `.bss`, and a program's share of it
is 224 KiB, `FLINT_STACK_CAPACITY`. The two move together: a capacity larger than
the array wraps the subtraction that places the floor, the floor lands above the
stack, and the guard fires almost at once. The 32 KiB the array holds past the
capacity is the room the trap path needs to report. It was 32 KiB of a 64 KiB
array until the calculator ran out of it at fifty-two terms.
| A string index outside the string | `flint: index out of range` | 134 |
| An arena allocation that does not fit | `flint: the arena is exhausted` | 134 |

A trap is a message on the serial port and a status. It is never a wrapped
value, and it is never a crash the program cannot see.

## Record spread

A record literal names the record its unnamed fields come from. The spread is
the one construct that produces a record without writing every field down, and
it produces a new block rather than rebinding the old.

```flint
type Opts = { out: string, format: int, margin: string };

let base: Opts = { out: "a.pdf", format: 1, margin: "10mm" };
let wider: Opts = { ..base, out: "b.pdf" };
```

`wider` is a new record whose `out` is `"b.pdf"` and whose `format` and `margin`
are the base's. `base` is untouched, because the spread allocated a second
block and copied two words into it.

Three rules follow. A field the literal names wins over whatever the base holds,
so `{ ..base, out: "b.pdf" }` carries the literal's `out` and not the base's. An
annotation is the authority on the order, because every reader of the value
walks the annotation's layout. And a base that is not a record is refused,
because it has no fields to contribute.

`{ ..xs, a: 1 }` where `xs` is a block reports
`E_FIELD_ACCESS_NOT_RECORD`, naming the type the base holds. Two spreads in one
literal are a parse error, because two bases would leave the order of the fields
undecided.

The spread is what makes a function that *returns a changed record* cheap to
write. Without it, every handler writes out all seventeen fields of the record
it rebuilds, and the language has no assignment to spare the typing.
## Blocks

A block holds one value per slot, and it holds how many. Both travel together,
so a reader checks a bound and a comparison compares values rather than
addresses.

```flint
let xs: [int] = [10, 20, 30];
show("first", xs[0]);        // 10
show("last", xs[2]);         // 30

let names: [string] = ["ann", "bo", "cy"];
say(names[1]);               // bo
```

A block is a pair in the arena: the first word names the values, laid out one
per word, and the second names how many there are. Every value is one word wide,
so a block is a list of words and not a list of bytes.

| Operation | Effect |
|---|---|
| `[a, b, c]` | A block of three values, in the arena |
| `xs[i]` | The value at index `i`, or a trap when `i` is out of range |
| `xs == ys` | True when both hold the same number of values and every pair is equal |
| `flint_rt_block_put(xs, i, v)` | A new block with element `i` replaced, and `xs` untouched |
| `flint_rt_block_append(xs, v)` | A new block one longer, with `v` at the end |
| `flint_rt_block_len(xs)` | How many values the block holds |

Three consequences follow from the shape. One block holds one type, so
`[1, "two"]` is refused at the literal rather than coerced. An index is checked
against the length before the read, so a program that walks too far reports the
index instead of reading whatever follows the arena. And a comparison follows
the values, so `[{x:1}] == [{x:1}]` is true where a pointer comparison would
call the two unequal.

An empty block needs its type from the annotation, as in `let empty: [int] = []`,
because an empty literal has nothing to infer from.

A block a program wants to change is rebuilt, and `flint_rt_block_put` answers
with one element replaced and the block it was given untouched. The index is the
runtime's to hold, because a rebuild that walks the block needs a start index and
the index that was searched for is not the index the walk starts at: passing the
wrong one drops every element before it and answers a plausible number. That
mistake was written three times before the runtime held the index, and an index
outside the block traps rather than answering with the block unchanged.

## The port

A port is a program written in another language, rewritten in Flint, gated
against the original's own answers. Two exist:

| Port | Original | Gate |
|---|---|---|
|  | the GSTIN validator |  |
|  | the CLI argument parser |  |

A port proves more than a unit test, because the original already says what the
right answer is and a port exercises features in combination. The argument
parser above found three gaps the unit tests had not: a block could not report
its own length, the runtime table could not spell a parameterized type, and a
record spread reordered the base's fields.

## Recursive records

A record may name itself, which is how a list or a tree is written. The
declaration is cut at the self-reference rather than unfolded, because unfolding
one never finishes and unfolding it a fixed number of times makes two spellings
of one type land on different shapes.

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

A walk through the declaration goes as deep as the program goes and no further,
because the declaration holds its own name at the position the program has not
reached yet. A declaration spells the types it holds, so a function the program itself
defines may not declare a parameter or an answer of `never` or `[never]`. Those
two shapes are what the runtime table spells for a word it moves without reading,
and both accept any type at a call. A parameter typed `never` would let a caller
hand a string to a body that read it as an int. A declaration of a runtime symbol
keeps them, because the runtime really does move those words without reading
them.

A branch is an option of the same declaration, which is the other
shape a recursive type takes. A `None` is typed by what the name says it can
hold, so a chain of them is built from named bindings rather than written out
inline:

```flint
type Node = { v: int, next: Option(Node) };

let last: Option(Node) = None;
let two: Option(Node) = Some({ v: 2, next: last });
let head: Option(Node) = Some({ v: 1, next: two });
```

A declaration that does not refer to itself is its shape, so a program that
spells the fields out inline and one that names the declaration answer wherever
either is required.

## Reading a branch

A `match` reads the payload of an option. It has one absent arm and one present
arm, and the order the two are written in does not matter. A match with one arm
is refused, because it would answer for half the values of its subject. When a
walk has several branches in a
row, a `let Some` reads one and leaves the path that has none:

```flint
type Tree = { v: int, l: Option(Tree), r: Option(Tree) };

fn spine(t: Option(Tree)): int {
  let Some(a) = t else { return 0 - 1; };
  let Some(b) = a.l else { return a.v; };
  let Some(c) = b.l else { return b.v; };
  return c.v;
}

spine(build(4, 1));    // 16, the leaf at the end of the left spine
```

One line per branch, against seven for a `match` and a `None` arm. The else
block must end in a `return`, because the name is unbound on that path and the
statements that follow read it. That is also what makes the unit return
necessary: a function that answers unit leaves the absent path with `return;`.

An initializer that is not an option is refused, and a block that does not leave
is refused, both with the reason named.

## Evaluation order

An expression is evaluated in the order it is written. A bridge call prints while
it runs, so the order is observable without the language granting a side effect
of its own, and every combining construct follows the written order:

| Written | Observed |
|---|---|
| `a + b + c` | a b c |
| `a + b * c` | a b c |
| `"s1" + "s2"` | s1 s2 |
| `f(x, y)` | x y |
| `[x, y, z]` | x y z |
| `{ p: x, q: y }` | x y |
| `{ ..base, b: x, c: y }` | base x y |
| `if c { t } else { f }` | c, then the arm that runs |

`scripts/contract-check.sh` runs one probe per construct and fails any that
observes a different order.

## Reading what a program was given

A program reads one byte at a time, and a byte is a number. The answer is minus
one when no byte ever arrived, which is how a program tells an empty line from a
byte that was zero, and how a guest with nobody typing finishes instead of
waiting for a keystroke no loader can deliver.

```flint
fn flint_rt_get_byte(): int {}
fn flint_rt_read_line(): Option(string) {}

let byte = flint_rt_get_byte();       // 102 for "flint", minus one at the end
// A line is Some of its bytes, with the terminator consumed. The end of the
// input is None, which is what lets a program read until the input runs out
// and a blank line still count as a line.
let Some(line) = flint_rt_read_line() else { return; };
```

A line is read up to its terminator and the terminator is consumed rather than
kept, because a line is its own value and the newline belongs to the stream. Both
endings end a line, so an input written with carriage returns reads the same.

The host reads file descriptor zero and the guest reads the 8250 receive register
of the same UART it writes its console through. `flint-kvm --input PATH` puts
bytes on the guest's serial port before it starts.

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

## Keyed blocks

A keyed block is a block whose entries are records with a string key in a field
they name `key`. Two operations answer with one, and neither changes the block it
was given, because a block is a value and a value does not change.

The key does not have to be the first field, because a record's fields sit at
fixed offsets in name order and the compiler passes the offset of the `key` field
to the runtime rather than assuming it is word zero. An element whose record
names no `key` field is refused, because there is no key to read.

```flint
type Entry = { key: string, value: int };

fn flint_rt_keyed_index(entries: [never], key: string): int {}
fn flint_rt_keyed_put(entries: [never], entry: never): [never] {}

let flags = flint_rt_keyed_put([], { key: "out", value: 1 });
let more = flint_rt_keyed_put(flags, { key: "format", value: 4 });
let at = flint_rt_keyed_index(more, "format");   // 1
let missing = flint_rt_keyed_index(more, "nope"); // -1
```

`flint_rt_keyed_index` walks the block and answers with the index of the entry
whose key matches, or minus one when no entry does. `flint_rt_keyed_put` answers
with a new block: an entry whose key the block already holds is replaced in
place, so the block keeps its length and its order, and an entry whose key is
new is appended, so the block grows by one.

Three consequences follow. The block an insert builds is a new block, so a
program that wants the old one keeps holding it. The entries are records, so a
key maps to a whole record and not to one word, and the record's first field
must be the string key because that is where both reads look. And the walk is
linear, because a block is a list of words, so a block of a hundred thousand
entries costs a hundred thousand comparisons.

`flint_rt_int_to_text(v)` answers with the decimal text of an integer, with a
minus sign when it is negative, so a program can build a sentence from a number
rather than printing one to the port.

The element type `never` in the two declarations is not a value the program
holds. It is the shape a table entry spells for a block whose elements nothing
reads by type: the runtime moves words, and the program says what those words
hold. It converts both ways, so a block of a known type answers from an insert
and goes into a lookup.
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

The path a `use` names resolves relative to the file that writes it, so a module
in a subdirectory names its neighbour without a prefix. The used file may use
a file of its own, and the expansion runs all the way down.

Three rules follow, and each is a refusal rather than a rule to remember. A
chain of files that comes back to one it already visited is refused, because the
expansion would never end, and the message names the file that closed the chain
and not the one the driver was handed. A file that names one that is not there
is refused, naming the path and what the read answered. And a name both files
declare is refused, because two declarations of one name leave it undecided
which one a call reaches. The three are not `E_` codes: a `use` failure happens
while the tree is still being built, and it reports itself as a message on
standard error rather than as a diagnostic a position owns.

The runtime bridge is in scope, so a program does not write the declarations
out to call it. `flint_rt_put_str` answers with the signature the runtime table
carries, and a program that writes the declaration down is checked against the
same table, so both spellings agree.

The canonical print shows the file as it was written, with its uses, so a round
trip through the printer reproduces the `use` a program started from. The
expansion happens before anything checks or emits, so by the time a type is
resolved a program is one flat tree.

That refusal is what makes a shared file a naming contract. `use` lays the used
file's declarations beside this file's own in one scope, so a program that wants
a helper under a name the shared file holds cannot import it: the two are the
same name in one scope, and the language refuses rather than picking. A shared
file therefore owns its names, and the corpus agrees on what they mean.
`examples/design/prelude.fl` holds eight output helpers -- `nl`, `sp`, `say`,
`label`, `show`, `yes`, `show_b`, `show_f` -- and seventy-nine of ninety-one
programs import them. A program that wants a labelled bool prints it with
`show_b`; a program that wants `show` to mean a bare integer calls its own
helper `put_line` and still imports the rest. Widening that file is not free: an
entry added to it is a name every importer now shares, and five files that had
spelled `show_f` out longhand became duplicate declarations the day it joined.

Two limits follow from the same rule. A file reached by two paths is laid out
once: the expansion tells a file it is walking now from a file it has already
read, so two libraries that share a third both see its declarations, a program
can import the prelude and a module that also imports it, and a shared file can
itself import another. The two uses of one file are one layout. A cycle is not a
diamond and is refused in the same breath: a file that uses one of the libraries
that uses it closes the chain while it is being walked.

And a `use` belongs at the top level. The expansion runs before anything checks
and reads the top level only, so a `use` written inside a block used to be legal
as a statement and inert as an import: the program ran with no error and without
the names it asked for, which is a program believing something untrue about
itself. It is refused now with `E_USE_NOT_AT_TOP_LEVEL`, in a function body and
in every block, because an import that adds nothing is a lie worth telling the
writer about.
## Assertions

A program checks itself, and a message travels with the check so a failure says
what it expected rather than where it happened.

```flint
assert twice(21) == 42, "twice doubles";
assert flint_rt_str_trim("  hi  ") == "hi", "trim removes the space around";
```

The condition must be a bool and the message must be a string, which are the
same two rules every other condition and every other written-down string
carries. A failing assertion writes `flint: assertion failed: <message>` to the
serial port and exits 134, the same status every trap carries, so a program that
fails its own check and a program that runs off the end agree on the number.

`examples/stress/assert_suite.fl` asserts the language's corners in one file,
and `examples/stress/assertfail.fl` asserts one thing that does not hold so the
trap itself is measured. Both run on the host and boot on the guest.
## Floats

A float is a finite IEEE 754 double, and a value that does not exist traps
rather than answering.

```flint
let price = 1299.50;
let gap = price - 1200.0;          // 99.500000
let half = price / 2.0;            // 649.750000
let cheaper = price < 1300.0;      // true
```

The language carries a float as its sixty-four bits in one word, exactly like
every other value, so a program can hold one in a frame word or pass it as an
argument. The bits become a number only inside the runtime, which is where the
checks live.

Four rules follow, and each is a refusal rather than a rule to remember. Division
by zero reports `flint: division by zero`. A result that leaves the finite
numbers reports `flint: a float <operation> left the finite numbers`. Zero has one
sign, so negating a positive zero reports `flint: negating a float left the finite
numbers`. And a literal that names no value the language holds is refused at the
checker, before a program runs.

An int and a float do not mix. `1 + 2.5` is `E_ARITHMETIC_OPERAND_NOT_INT`, and a
program that wants a price divided by a count writes the conversion down:
`flint_rt_f_of_int(count)`. That is what keeps a program from reading a whole
number where a real one belongs.

Six digits past the point are kept, because a double carries about fifteen
significant digits and a price or a percentage does not need more. The rounding is
to the nearest, and a value that rounds to zero prints as zero.

A decimal text is read by accumulating the digits into a double, which is the
nearest double for every text this language can be asked to read. A text with no
number in it is refused.

## Conformance

`examples/stress/conformance.fl` asserts the language's boundaries in one file,
and a failure names the invariant rather than a line of output to read. The
boundaries it covers: the largest and smallest word and the two sums that leave
them, division truncating toward zero from both sides, every escape a literal
carries, the empty string and the all-space one, a slice with both ends equal and
a range past the end, three levels of field access, an option beside a record, a
block of blocks, a spread of a spread, a keyed block replacing rather than
growing, integers in bases sixteen and thirty-six, and a loop at zero, one, and
fifty passes.

Writing it found two real defects, and neither a single-feature test had reached.
A descriptor wrote the word kind for a field holding an option, so
`{ opt: Some(1) }` compared unequal to another `{ opt: Some(1) }` because two
blocks lived at two addresses. And `x == None` was refused, because a bare None
had no annotation to take a type from; the side that is not a None is checked
first, and the None takes the type beside it.


## A formatter

`flintc --format file.fl` writes the canonical source back, and
`flintc --fmt-check file.fl` reports whether a file already reads canonically
without writing anything. `scripts/fmt-check.sh` runs the check over every Flint
file in the repository.

The printer is the language's own, so a canonical file is the one the compiler
would print and reparse, and a program that rounds-trips once is stable after
that. A run of comments is separated from the code it explains, which is where a
program puts the blank line and a formatter keeps.

A comment is prose a program carries. The lexer records every comment with its
position, and the printer writes each one before the statement it precedes, so a
formatted file keeps what its author wrote rather than the tree it parsed into.


## A session

`flintc --repl` reads lines from stdin, answers each one, and keeps everything
declared so far. The language has no mutable state, so a session is a program that
grows rather than a process that carries one: every line a declaration makes is
kept, and the next line is checked against the program those declarations spell.

A bare expression is answered by compiling the whole program so far with one main
that prints that expression's value, so the answer is always the one the compiler
itself would give. The checker names the type of the value, and the printer calls
the runtime function that spells it. A unit answers nothing, and a value the
language has no spell for answers with its type rather than a lie about what it
is.

A line the checker refuses answers with its diagnostic, counted against the line
that was typed, and the session continues.


## Formatting

The canonical printer decides where a line goes, and two rules do most of the
work.

A condition is bounded by parens, so an `else if` chain reads as separate
conditions rather than as one run-on line. An arm that holds a value prints on one
line with no semicolon, because a value is not a statement. An arm that holds
statements expands and keeps the semicolon it needs.

```flint
let sign = if (n < 0) { -1 } else if (n == 0) { 0 } else { 1 };   // one line
if (n < 0) { return -1; };                                        // six lines
```

A negative literal is `-1`, not a subtraction. The negation of a *variable* is
`-x` and traps on the one value it cannot answer, which is the same rule every
other arithmetic operator carries. The grammar accepts a condition without parens,
and the canonical form is the one with them.

Re-formatting the corpus with these rules made it 146 lines shorter across 24 files.
## Option

Absence is a value. `None` carries nothing and `Some(v)` carries one, and the
payload is reached only through `Some`, so a program cannot read what is not
there.

```
let present: Option(int) = Some(41);
let absent: Option(int) = None;

match present {
    None => say("no value"),
    Some(v) => show("present", v),
}

absent == absent            // true
present == Some(41)         // true
present == Some(7)          // false
present == absent           // false
```

An option is a two-word block: the tag, then the payload. `Some` writes one and
`None` writes zero, and a comparison reads the tag before the payload. Two
options are equal when their tags are equal and, when a value is present, their
payloads are equal by the rule the payload's own kind carries, so a record
payload compares field by field and a string payload byte by byte.

The payload is bound only in the present arm. The absent arm has no name to
bind, which is why `Some(p) => p.a` compiles and no equivalent on `None`
exists.

A `None` is typed by what the program around it names. Where nothing reachable
names it, the compiler says so and says what to write, because "None has no
payload" reads like a rule about `None` rather than a hole in one place. A block
of options infers from whichever element carries the type, so `[None, Some(1)]`
holds one type without an annotation.

## What the language does not contain

These are absent from the grammar rather than forbidden by a rule, so no flag
turns them on:

`any`, casts, non-null assertions, assignment, `null`, `undefined`, truthiness,
`NaN`, `-0`, implicit conversion, floats, maps, tuples, `for..in`, `delete`,
`eval`, `this`, prototypes, getters, setters, exceptions,
ambient globals, `&&`, `||`, `switch`, `try`, `class`, and inheritance.

## Error codes

The checker reports 33 codes, and the emitter nine more. Each is stable, so a
test or an editor matches on the string rather than on a message. The full list:

```
E_UNKNOWN_NAME                    E_DUPLICATE_LET
E_UNKNOWN_TYPE_NAME               E_CONDITION_NOT_BOOL
E_WILDCARD_IN_USER_SIGNATURE      E_USE_NOT_AT_TOP_LEVEL
E_NOT_OPERAND_NOT_BOOL            E_ARITHMETIC_OPERAND_NOT_INT
E_COMPARISON_OPERAND_NOT_INT      E_EQUALITY_OPERAND_MISMATCH
E_RECORD_FIELD_MISMATCH           E_RECORD_EXTRA_FIELD
E_RECORD_MISSING_FIELD            E_DUPLICATE_RECORD_FIELD
E_FIELD_ACCESS_NOT_RECORD         E_UNKNOWN_FIELD
E_CALL_NOT_FUNCTION               E_ARGUMENT_COUNT_MISMATCH
E_ARGUMENT_TYPE_MISMATCH          E_RETURN_TYPE_MISMATCH
E_ANNOTATION_MISMATCH             E_RUNTIME_SIGNATURE_MISMATCH
E_MATCH_ARMS_MISMATCH             E_INDEX_NOT_ON_ARRAY
E_INDEX_NOT_AN_INT                E_ARRAY_ELEMENT_TYPE_MISMATCH
E_BRANCH_TYPE_MISMATCH
E_TRANSIENT_ALIASED               E_TRANSIENT_CONSUMED
E_TRANSIENT_NOT_STORABLE
E_VOLATILE_ADDRESS                E_VOLATILE_COMPARED
E_VOLATILE_NOT_STORABLE
E_CODEGEN_TOO_MANY_PARAMETERS     E_CODEGEN_TOO_MANY_ARGUMENTS
E_CODEGEN_EQUALITY_ON_AGGREGATE   E_CODEGEN_RECORD_ALIAS_UNRESOLVED
E_CODEGEN_KEYED_BLOCK_NEEDS_A_KEY
E_CODEGEN_UNKNOWN_TYPE_NAME       E_CODEGEN_UNKNOWN_RECORD_FIELD
E_CODEGEN_UNKNOWN_NAME            E_CODEGEN_UNKNOWN_BRIDGE
```

E_UNKNOWN_NAME                    E_DUPLICATE_LET
E_UNKNOWN_TYPE_NAME               E_CONDITION_NOT_BOOL
E_NOT_OPERAND_NOT_BOOL            E_ARITHMETIC_OPERAND_NOT_INT
E_COMPARISON_OPERAND_NOT_INT      E_EQUALITY_OPERAND_MISMATCH
E_RECORD_FIELD_MISMATCH           E_RECORD_EXTRA_FIELD
E_RECORD_MISSING_FIELD            E_DUPLICATE_RECORD_FIELD
E_FIELD_ACCESS_NOT_RECORD         E_UNKNOWN_FIELD
E_CALL_NOT_FUNCTION               E_ARGUMENT_COUNT_MISMATCH
E_ARGUMENT_TYPE_MISMATCH          E_RETURN_TYPE_MISMATCH
E_ANNOTATION_MISMATCH             E_RUNTIME_SIGNATURE_MISMATCH
E_INDEX_NOT_ON_ARRAY              E_INDEX_NOT_AN_INT
E_ARRAY_ELEMENT_TYPE_MISMATCH
E_BRANCH_TYPE_MISMATCH
E_CODEGEN_TOO_MANY_PARAMETERS     E_CODEGEN_TOO_MANY_ARGUMENTS
E_CODEGEN_EQUALITY_ON_AGGREGATE   E_CODEGEN_RECORD_ALIAS_UNRESOLVED
E_CODEGEN_KEYED_BLOCK_NEEDS_A_KEY
E_CODEGEN_UNKNOWN_TYPE_NAME       E_CODEGEN_UNKNOWN_RECORD_FIELD
E_CODEGEN_UNKNOWN_NAME            E_CODEGEN_UNKNOWN_BRIDGE
```

## Memory, as the language shows it

One arena, one MiB, static memory. A record is an allocation. A string literal
is not, because it points into read-only memory. Values are immutable, so no
reference cycle can exist, which is why there is no collector and no reference
count. Freeing is dropping the arena, and nothing drops it while the program
runs.

The compiler carries a stack floor so a program that runs out of stack reports
exhaustion rather than walking into whatever memory sits below.
## The type matrix

`scripts/matrix-check.sh` probes every ordered pair of types, once each, on the
host and on a guest. 210 pairs, 199 refused, 11 ran. The eleven that run are
`never`, which is deliberate: a runtime declaration spells `never` for a parameter
the runtime moves without reading, and `[never]` for a block it only counts. The
rule that lets either accept any type is the same one an error needs.

A function declaring `never` and returning a value is refused with
`E_RETURN_TYPE_MISMATCH`, because that is where the rule would otherwise let a
program name one type for a value that holds another.
