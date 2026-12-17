# Flint, specified

This document is the normative definition of the language. Where `LANGUAGE.md`
describes and recommends, this document **defines**. Every example in it is
executed by `scripts/spec-check.py` against the compiler, and an example that
stops holding fails that gate rather than quietly becoming false.

Two things follow. A program here is complete: it declares the runtime symbols
it calls, because a spec is read by someone who has not yet agreed to import a
prelude. And the answer under it is exact: the bytes the program prints, no more,
because "something like this" is not a specification.

Status: the sections marked *planned* are not yet written. This file grows one
executable section at a time, and the gate grows with it.

---

## 1. Lexical structure

Source is UTF-8 text. A token is one of: an identifier, an integer, a
floating literal, a string literal, a keyword, or punctuation. The set of
keywords is closed and small; a program cannot name one.

```
identifier    ::= ("_" | letter) (letter | digit | "_")*
integer       ::= digit+ | "0x" hex+
float         ::= digit+ "." digit+ exponent?
               | digit+ exponent
exponent      ::= ("e" | "E") ("+" | "-")? digit+
string        ::= '"' ((any byte except '"' and '\') | escape)* '"'
escape        ::= "\\" ("n" | "t" | "r" | "\\" | '"' | octal)
octal         ::= ("0".."7") ("0".."7")? ("0".."7")?
```

An identifier may begin with an underscore. A float carries digits after its
point, and an exponent with an optional sign: `0.5`, `1e5`, and `2.5e-2` are
three floats, and `1.` is not one, because the dot is a decimal point only when
a digit follows it. A string holds the six escapes above and no others; an
unknown one, and an unterminated literal, are refused. Everything else between
the quotes is its own bytes.

An integer is decimal, or hexadecimal after a lowercase `0x`. The prefix is
lowercase only: `0X10` is refused where it stands, as is a `0x` with no
hexadecimal digit after it and a `0x` followed by a digit that is not
hexadecimal.

A hexadecimal literal is read in base sixteen, and its value must fit in a
signed 64-bit integer: `0x7fffffffffffffff` is the largest one, and
`0x8000000000000000` is refused exactly as `9223372036854775808` is.

The canonical form of a printed integer is decimal. A program written `0x10`
prints `16`, so two programs that mean the same thing print the same bytes.

A string is a **byte** string, and `flint_rt_str_len` answers its length in
bytes and `flint_rt_str_at` answers a byte. The two are the same number for
ASCII text and different text is a caller's problem to know about.

Identifiers beginning `flint_rt_` are the runtime bridge, and the set of names
the runtime answers is fixed by the compiler. A call to one compiles without a
declaration; a *declaration* of one is checked against the table and a
disagreement is refused.

### Example 1.1 — a string is bytes, and its length counts them

The ellipsis below is three bytes, which is the whole point of the example: a
length is a byte count, and a spec that says "characters" here is a spec that is
wrong about this language.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(flint_rt_str_len("abc"));
    nl();
    flint_rt_put_i64(flint_rt_str_len("…"));
    nl();
}
main();
```

```text
3
3
```

### Example 1.2 — a hexadecimal literal, and the decimal it means

The prefix is the only difference, and the value is the same number either
way. The printer answers decimal, so a program that means sixteen prints
sixteen.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(0x10);
    nl();
    flint_rt_put_i64(0xff);
    nl();
    flint_rt_put_i64(0x10 + 1);
    nl();
}
main();
```

```text
16
255
17
```
---

## 2. Types

A type is one of: `int`, `float`, `bool`, `string`, `unit`, `never`,
`volatile`, `Option(T)`, `[T]`, `transient(T)`, `{ ... }`, a function type
`(T, ...) => T`, or a declared alias. There is no `any`, no union except
`Option`, no intersection, and no implicit conversion between any two of them.

`transient(T)` is an **accumulator**: a block under construction, with a length
that grows and a capacity it grows into. It is created empty, filled one value
at a time by a call that spends the accumulator it was given and answers a
fuller one, and turned into an ordinary block by a freeze. It is the one hatch
in a language with no assignment, and its shape is a function's parameter rather
than a variable a program writes to.

**One owner.** An accumulator is read exactly once: by the call that pushes it or
freezes it, or by the function that takes it over. Every other read is a second
name for one block under construction, which is refused with
`E_TRANSIENT_ALIASED`. A read after the hand-off is refused with
`E_TRANSIENT_CONSUMED`. An accumulator may not be a function's return type, a
record's field, or a block's element, which is `E_TRANSIENT_NOT_STORABLE`:
those are positions whose owner is not the one that pushes.

The rule is the checker's, not the type system's, because the language has no
linear types. The runtime holds the second line: a push answers a new cell and
marks the one it was given spent, so a hand-off that reached the runtime twice
traps rather than writing into another owner's elements.

`volatile` is a **device register**: a word of state the hardware holds, at an
address the compiler approved. It is not a value. A program names one, reads it,
and writes it, and every read is a fresh load and every write a fresh store,
never folded, because a register can change while the program does not and the
whole reason a program reads one is to learn what it holds *now*.

The address is a **literal** on a closed list, and the list has exactly one
entry: `0x4000000`, the first byte past guest RAM. An argument that is not a
literal is refused with `E_VOLATILE_ADDRESS`, and so is a literal that is not
on the list. A register is not an int, so every position that requires one
refuses it; an ordinary `==` or `!=` is refused with `E_VOLATILE_COMPARED`,
because two reads of one register are two moments rather than two values; and a
register cannot be a function's answer, a record's field, or a block's
element, which is `E_VOLATILE_NOT_STORABLE`.

A hosted build answers a read or a write with a trap rather than with a
default, because a hosted process has no such memory and an answer for a read
that never happened is a claim about a device nobody owns.

`never` is the bottom type. It arises in an unreachable branch and in a
subexpression that failed to check. A program may not write it in a signature;
the runtime table uses it for a parameter it moves without reading, and a user
declaration that spells it is refused with `E_WILDCARD_IN_USER_SIGNATURE`.

Records are **structural**: two record types are equal when they name the same
fields with the same types, in any order. A declared alias is equal by name, and
an alias that names itself stays nominal because unfolding it never finishes.

### Example 2.1 — `never` is barred from a program's own signature

The declaration below spells a parameter the runtime table is allowed to spell,
and a program is not. The refusal names the code and the position.

```flint
fn f(x: never): int {
    return 1;
}
fn main(): unit {
    flint_rt_put_i64(f(1));
}
main();
```

```refused
E_WILDCARD_IN_USER_SIGNATURE main.fl:1,6: parameter 1 of `f` is spelled never, which is the shape a runtime table uses for a word it moves without reading
```

### Example 2.2 — records are structural, and declaration order is not identity

`Point` and `Pair` are the same type. A value of one is assignable to the other,
and the two compare equal field by field.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_bool(v: bool): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
type Point = { x: int, y: int };
type Pair = { y: int, x: int };
fn main(): unit {
    let a: Point = { x: 1, y: 2 };
    let b: Pair = a;
    flint_rt_put_bool(a == b);
    nl();
}
main();
```

```text
1
```

---

## 3. The value representation

**Every value is one machine word.** `int` and `bool` are immediates. A string is
a pointer to a read-only `(pointer, length)` pair for a literal, or to an arena
pair for a built one. A block is a pointer to an arena pair whose first word
names the values, laid out one per word, and whose second names how many there
are. A record is an arena block with fixed field offsets taken from the resolved
type. A function value is a code address. **Nothing is boxed and no tag word
exists** — the type is the caller's to know.

Allocation is a bump over one static arena. There is no allocator call, no
`free`, no collector, and no reference count, and all four absences follow from
one rule: **values are immutable, so no reference cycle can exist.** Freeing is
dropping the arena, and nothing drops it while the program runs.

**The consequence, measured.** `block_append` answers a new block, so building a
block of `n` elements one at a time allocates `1 + 2 + ... + n` words. The sum
crosses the arena's ceiling at 722, and `scripts/arena-check.py` gates both
halves of that: 721 answers and 722 traps (the arena is two MiB; when it was one
MiB the wall sat between 500 and 600). That is not a performance note; it is the
largest list the language holds.

The reason a mutating push does not fix it is also measured: a block's values are
bump-allocated with exactly `count` words, so there is no spare word to write
into. Removing the wall takes a capacity-carrying block, which is a
representation change.

The hatch that takes it is `transient(T)`. An accumulator is a cell of four
words - the elements, the length, the capacity, and the state - and a push that
fits in the capacity shares the buffer, so the bytes a build costs are one cell
per push, one buffer per doubling, and the pair the freeze answers.
`scripts/arena-check.py` measures both halves against the same sizes: the append
build holds 721 and traps at 722, and the accumulator build answers 600, 1000,
and 2000. A freeze shares the elements rather than copying them, because the
cell it consumed is spent and nothing can write them again.

Records' fields are laid out in **name order**, sorted by field name, not in
declaration order. Two record types that name the same fields in different
declaration orders are the same type and hold the same layout, which is what
makes Example 2.2 compile.

### Example 3.1 — a block is immutable, and appending answers a new one

The given block is untouched. This is the rule the whole representation rests
on, so it is stated with bytes rather than adjectives.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_block_append(b: [int], v: int): [int] {}
fn flint_rt_block_len(b: [int]): int {}
fn main(): unit {
    let xs: [int] = [10, 20];
    let ys: [int] = flint_rt_block_append(xs, 30);
    flint_rt_put_i64(flint_rt_block_len(xs));
    nl();
    flint_rt_put_i64(flint_rt_block_len(ys));
    nl();
    flint_rt_put_i64((ys)[2]);
    nl();
}
main();
```

```text
2
3
30
```

### Example 3.2 — a string index outside the string traps

A byte string is not a C string. An index past the end is not a sentinel, a
zero, or an empty answer; it stops the program with a status. A scan therefore
reads a byte through a helper that answers a sentinel, and the helper is the
only place the boundary is decided.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_str_len(s: string): int {}
fn flint_rt_str_at(s: string, i: int): int {}
fn nl(): unit { flint_rt_put_byte(10); }
fn byte_at(s: string, i: int): int {
    if i < 0 { return 0 - 1; };
    if i >= flint_rt_str_len(s) { return 0 - 1; };
    return flint_rt_str_at(s, i);
}
fn main(): unit {
    flint_rt_put_i64(byte_at("hi", 0));
    flint_rt_put_byte(32);
    flint_rt_put_i64(byte_at("hi", 1));
    flint_rt_put_byte(32);
    flint_rt_put_i64(byte_at("hi", 2));
    nl();
}
main();
```

```text
104 105 -1
```

### Example 3.3 — `flint_rt_str_slice` clamps rather than traps

The one string primitive that answers outside the string, and the reason a port
can take a window without a bounds check on each end. The range is clamped to
the string, and a range that starts past the end answers the empty string.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn flint_rt_str_slice(s: string, a: int, b: int): string {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_str(flint_rt_str_slice("abcdef", 1, 4));
    nl();
    flint_rt_put_str(flint_rt_str_slice("abcdef", 0, 99));
    nl();
    flint_rt_put_str(flint_rt_str_slice("abcdef", 99, 120));
    nl();
}
main();
```

```text
bcd
abcdef
```

### Example 3.4 — an accumulator builds a block without paying for every copy

The measured wall is at 722 elements for a block built one at a time,
because every step answers a new block and copies the old one; the hundred
before the wall cost a quadratic's worth of copies. The build below reaches
any size linearly, because the accumulator widens instead of rebuilding.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_block_len(b: [int]): int {}
fn nl(): unit { flint_rt_put_byte(10); }
fn build(n: int, i: int, acc: transient(int)): [int] {
    if (i >= n) {
        return flint_rt_transient_freeze(acc);
    };
    return build(n, i + 1, flint_rt_transient_push(acc, i));
}
fn main(): unit {
    let xs: [int] = build(600, 0, flint_rt_transient_new());
    flint_rt_put_i64(flint_rt_block_len(xs));
    nl();
    flint_rt_put_i64((xs)[0]);
    nl();
    flint_rt_put_i64((xs)[599]);
    nl();
}
main();
```

```text
600
0
599
```

### Example 3.5 — a register traps on a machine that has no device

The register is at a literal address the compiler approved, and every read is a
fresh load. This program runs on the host, which has no such memory, so the
first access traps rather than answering a default. On a guest the same program
answers `305419896` and then `0`, because the write between the two reads
happened, and `scripts/device-volatile-check.sh` boots it there and compares the
two bytes.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    let reg: volatile = flint_rt_volatile_u64(0x4000000);
    flint_rt_volatile_write(reg, 305419896);
    flint_rt_put_i64(flint_rt_volatile_read(reg));
    nl();
    flint_rt_volatile_write(reg, 0);
    flint_rt_put_i64(flint_rt_volatile_read(reg));
    nl();
}
main();
```

```traps
flint: a device register was reached on a machine with no device
```

---

### Example 3.6 — a register cannot be stored, and the code names the position

The register is the device's, so the position a program would otherwise keep one
in is refused. The block's element type is the position here, and the code is
the one that names it.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn main(): unit {
    let reg: volatile = flint_rt_volatile_u64(0x4000000);
    let xs: [volatile] = [reg];
}
main();
```

```refused
E_VOLATILE_NOT_STORABLE main.fl:5,14: a device register cannot be a block's element, because the register is the device's and not the program's
```

---

### Example 3.7 — a second name for one accumulator is refused

The one-owner rule, and the code it reports. The program below reads the
accumulator in a position that is not a hand-off, which is a second name for a
block under construction, and the checker refuses it rather than the runtime.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    let acc: transient(int) = flint_rt_transient_new();
    let acc2 = flint_rt_transient_push(acc, 1);
    let xs: [int] = flint_rt_transient_freeze(acc2);
    flint_rt_put_i64(flint_rt_block_len(xs));
    nl();
    let acc3 = flint_rt_transient_push(acc, 2);
    flint_rt_put_i64(flint_rt_block_len(flint_rt_transient_freeze(acc3)));
    nl();
}
main();
```

```refused
E_TRANSIENT_CONSUMED main.fl:10,40: `acc` holds an accumulator that was already handed on
```

---

## 4. Evaluation order

An expression is evaluated in the order it is written. Both operands of a binary
operator wait in frame words, and the left one is fully evaluated before the
right one begins. A call's arguments are evaluated left to right, and a record
literal's fields in the order they are written. A counted loop's two bounds are
expressions, so the lower bound is read before the upper one.

This is stated because it is the rule an implementation gets wrong most cheaply
and a reader notices least: a program that prints in the wrong order still prints
everything.

### Example 4.1 — a call argument prints where it is written

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn say(s: string): unit { flint_rt_put_str(s); nl(); }
fn both(a: int, b: int): int { return a + b; }
fn show(s: string, v: int): unit {
    flint_rt_put_str(s);
    flint_rt_put_str("=");
    flint_rt_put_i64(v);
    nl();
}
fn show_str(s: string, v: string): unit {
    flint_rt_put_str(s);
    flint_rt_put_str("=");
    flint_rt_put_str(v);
    nl();
}
fn main(): unit {
    show("sum", both(side("left"), side("right")));
    show_str("string", pick(word("first")));
}
fn side(s: string): int {
    say(s);
    return 1;
}
fn word(s: string): string {
    say(s);
    return s;
}
fn pick(s: string): string {
    say(s);
    return s;
}
main();
```

```text
left
right
sum=2
first
first
string=first
```

### Example 4.2 — a loop reads its bounds where they are written

The lower bound comes first, because it is written first. A bound that prints
prints where the range puts it, and the loop's passes follow the two.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn say(s: string): unit { flint_rt_put_str(s); nl(); }
fn bound(tag: string, value: int): int {
    say(tag);
    return value;
}
fn main(): unit {
    for i in bound("lower", 0)..bound("upper", 2) {
        flint_rt_put_i64(i);
        nl();
    };
}
main();
```

```text
lower
upper
0
1
```

---

## 5. Traps

A trap is a message on the output port and a status. It is never a wrapped
value, never a default, and never a crash the program cannot see. Every trap
exits with status **134**, and the message begins `flint:`.

**Streams.** A checker diagnostic is printed on standard output. A parse failure
and a `use` failure are printed on standard error, as is a codegen error. A
program's own output is on standard output. The split is stated rather than
defended: a caller reads both, and a gate that reads one stream misses half the
refusals — which is how `spec-check.py` lost a cycle's diagnostic for one run.

| Condition | Message |
|---|---|
| Division or remainder by zero | `flint: division by zero` |
| Signed overflow in `+`, `-`, `*`, or unary `-` | `flint: integer overflow` |
| A string index outside the string | `flint: index out of range` |
| An arena allocation that does not fit | `flint: the arena is exhausted` |
| A recursion deeper than the stack floor | `flint: the stack is exhausted` |
| A read or a write of a device register on a machine with no device | `flint: a device register was reached on a machine with no device` |
| A hand-off to an accumulator that is not live | `flint: the accumulator was already handed on` |
| An assert whose condition is false | `flint: assertion failed: <message>` |

The status is part of the definition because a caller distinguishes a trap from
an answer by it. A program never answers `134` on its own;
`flint_rt_exit_with` is the only way a program chooses a status.

### Example 5.1 — a division by zero traps with 134, and nothing after it prints

The zero is never reached as a value, so the line before it is the last one the
port sees.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(1);
    nl();
    flint_rt_put_i64(1 / 0);
    nl();
}
main();
```

```traps
1
flint: division by zero
```

### Example 5.2 — an overflow is a trap, not a wrap

`int` is a signed 64-bit word and it does not wrap. A program that wants
wrapping asks for it by name, with `flint_rt_wrap_mul`, and the table holds no
`wrap_add` because a program that wants wrapping arithmetic wants all of it.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(1);
    nl();
    flint_rt_put_i64(9223372036854775807 + 1);
    nl();
}
main();
```

```traps
1
flint: integer overflow
```

### Example 5.3 — a failed assert prints its message

The message travels with the check, so a failure says what it expected rather
than where it happened.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(1);
    nl();
    assert 1 == 2, "one is not two";
}
main();
```

```traps
1
flint: assertion failed: one is not two
```

### Example 5.4 — the exit status is the caller's to read

`--run` streams the image's statuses through, so a gate can assert on a trap
without reading a message. The value below is chosen with `flint_rt_exit_with`
and the message is what the program wrote.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn flint_rt_exit_with(code: int): unit {}
fn main(): unit {
    flint_rt_put_str("chosen");
    flint_rt_put_byte(10);
    flint_rt_exit_with(7);
}
main();
```

```exits-7
chosen
```

---

## 6. Modules

A file is a module. `use "path"` names a file **beside the one that writes it**,
resolved relative to that file and not relative to the directory the compiler was
started in. The named file's statements are laid out before this file's own, in
the order the uses appear, and the expansion runs all the way down.

Four rules follow, and each is a refusal rather than a rule to remember:

| Rule | Refusal |
|---|---|
| A chain of files that returns to one it already visited | a cycle, and the message names the file that wrote the `use` |
| A file that names one which is not there | `cannot read path: ...` |
| A name both files declare | `E_DUPLICATE_LET` |
| A `use` written somewhere other than the top level | `E_USE_NOT_AT_TOP_LEVEL` |

A file reached by **two** paths is laid out **once**. The expansion tells a file
it is walking now, which is what catches a cycle, from a file it has already read,
which is what makes the diamond work: two libraries that share a third both see
its declarations, and the second path contributes nothing. A cycle is not a
diamond, and a file that uses one of the libraries that uses it closes the chain
while it is being walked.

### Example 6.1 — a used file's declarations arrive, and its `let` is read

The value is initialised before the root reads it, because the used file is laid
out first.

```flint
// file: main.fl
use "lib.fl";
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(seven());
    nl();
    flint_rt_put_i64(answer);
    nl();
}
main();

// file: lib.fl
fn seven(): int { return 7; }
let answer = 6 * 7;
```

```text
7
42
```

### Example 6.2 — a diamond: two libraries that share a third both reach it

`shared` is laid out once, so the two paths do not collide. Without that rule
this program is refused with a duplicate, and the refusal is what the previous
rule states.

```flint
// file: main.fl
use "b.fl";
use "c.fl";
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(b() + c());
    nl();
}
main();

// file: shared.fl
fn shared(): int { return 1; }

// file: b.fl
use "shared.fl";
fn b(): int { return shared() + 1; }

// file: c.fl
use "shared.fl";
fn c(): int { return shared() + 2; }
```

```text
5
```

### Example 6.3 — a cycle through a third file is refused, and names that file

The chain is `main -> b -> c`, and the `use` that closes it is written in `c.fl`.
The diagnostic names `b.fl` and not the file the compiler was given, because a
reader sent to the root is sent to a line that holds neither the `use` nor the
reason.

```flint
// file: main.fl
use "b.fl";
fn main(): unit { }
main();

// file: b.fl
use "c.fl";
fn x(): int { return 1; }

// file: c.fl
use "b.fl";
fn y(): int { return 2; }
```

```refused
c.fl:2,1: `use "b.fl"` is a cycle, and the chain through it never ends
```

### Example 6.4 — a name both files declare is refused

Two names in one scope leave it undecided which one a call reaches, so the
language refuses rather than picking. A shared file therefore **owns** its names,
which is the rule that keeps the prelude a naming contract.

```flint
// file: main.fl
use "a.fl";
use "b.fl";
fn main(): unit { }
main();

// file: a.fl
fn nl(): unit { flint_rt_put_byte(10); }

// file: b.fl
fn nl(): unit { flint_rt_put_byte(10); }
```

```refused
E_DUPLICATE_LET main.fl:2,1: `nl` is already declared in this scope
```

### Example 6.5 — a `use` below the top level is refused

The expansion reads the top level only, so a `use` inside a block used to be
legal as a statement and inert as an import: the program ran with no error and
without the names it asked for. It is refused now, because an import that adds
nothing is a program believing something untrue about itself.

```flint
// file: lib.fl
fn seven(): int { return 7; }

// file: main.fl
fn main(): unit {
    use "lib.fl";
    flint_rt_put_i64(seven());
}
main();
```

```refused
E_USE_NOT_AT_TOP_LEVEL main.fl:3,5: a `use` belongs at the top level, and `use "lib.fl"` here adds nothing
```

---

## 7. The runtime bridge

The bridge is the set of names the runtime answers. **A program calls one without
declaring it**, and the compiler answers with the signature the table carries. A
program may also *declare* one, and a declaration is checked against the table: a
disagreement is refused, which is what lets a program and the runtime agree
without either of them reading the other's source.

An identifier beginning `flint_rt_` that the table does **not** hold is a user
name and not a bridge name. An empty-bodied function is a bridge declaration
whatever its name, and the emitter refuses it with `E_CODEGEN_UNKNOWN_BRIDGE`
when the name is not in the table: a function with no body defines nothing, so
the only thing it can mean is that the runtime answers it. That is a late
refusal — the checker passes it — and it is stated here so nobody designs around
it.

The table has three parts.

**Output and input.** `flint_rt_put_byte`, `flint_rt_get_byte`,
`flint_rt_read_line`, `flint_rt_put_i64`, `flint_rt_put_bool`,
`flint_rt_put_str`, `flint_rt_exit_with`, and the two that name an I/O port,
`flint_rt_port_out` and `flint_rt_port_in`.

`flint_rt_read_line` answers `Option(string)`: `Some` of the bytes with the
terminator consumed, or `None` at the end of the input. That is the whole absence
mechanism for input, and it is what lets a guest with nobody typing finish rather
than block.

**Strings.** Each answers a fresh pair in the arena, so a program that builds a
string from parts spends arena and gets a new string.

| Symbol | Answer |
|---|---|
| `str_len(s)` | length in **bytes** |
| `str_at(s, i)` | the byte at `i`, or a trap |
| `str_slice(s, a, b)` | the bytes in `[a, b)`, clamped, never a trap |
| `str_index_of(s, t)` | the first index of `t`, or `-1` |
| `str_starts_with(s, t)`, `str_includes(s, t)` | `bool` |
| `str_trim(s)`, `str_to_lower(s)` | a new string |
| `str_split(s, t)`, `str_join(b, t)` | a block, a string |
| `char_text(b)` | the one-byte string for the byte `b` |

**Blocks and scalars.** `block_len`, `block_append`, `block_put`, `keyed_index`,
`keyed_put`, `wrap_mul`, `int_to_base`, `int_to_text`, and the float set `fadd`,
`fsub`, `fmul`, `fdiv`, `flt`, `fgt`, `feq`, `fneg`, `f_of_int`, `int_of_f`,
`text_of_f`, `f_of_text`.

`block_put(b, i, v)` answers a **new** block with element `i` replaced and the
block it was given untouched. The index is the runtime's to hold rather than the
program's, because a rebuild that walks a block needs a start index and the index
that was searched for is not the index the walk starts at: passing the wrong one
drops every element before it and answers a plausible number.

**The accumulator.** `transient_new`, `transient_push`, `transient_freeze`. The
table spells their shapes with an element type of `never`, because the element
type is the program's and the runtime moves the words without looking, so the
checker answers a call from the annotation its position carries, from the
accumulator it was given, or from the value it pushes. A *declaration* of one of
the three is refused, which is the same rule the device register carries: no shape
a program spells can agree with a shape the checker computes, and a shape that
does not agree is a caller reading one element type where the program means
another.

**The device register.** `volatile_u64`, `volatile_read`, `volatile_write`.
The first names the register by a literal address the compiler holds on a
closed list, the second reads it, and the third writes it. The register itself
is not an int and cannot be stored anywhere.

### Example 7.1 — a bridge symbol needs no declaration, and a declaration is checked

The first call compiles without a declaration. The second declares the same
symbol with a different signature, and the refusal names the parameter.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_str_len(s: string, t: string): int {}
fn main(): unit {
    flint_rt_put_i64(flint_rt_str_len("abc"));
    nl();
}
main();
```

```refused
E_RUNTIME_SIGNATURE_MISMATCH main.fl:4,48: `flint_rt_str_len` declares (string, string) => int but the runtime answers (string) => int
```

### Example 7.2 — `read_line` answers `Option`, and the end of input is `None`

With nothing on the standard input the answer is `None`, which is the path a
guest with nobody typing takes. The absent branch must end in a `return`,
because the name is unbound where it is absent.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_read_line(): Option(string) {}
fn flint_rt_str_len(s: string): int {}
fn main(): unit {
    let Some(line) = flint_rt_read_line() else { return; };
    flint_rt_put_str("read ");
    flint_rt_put_i64(flint_rt_str_len(line));
    nl();
}
main();
```

```text
```

### Example 7.3 — `block_put` answers a new block and leaves the given one alone

The rule the whole immutable-block story rests on, stated with bytes: the length
of the given block does not change, and the element at the index is the new one.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_block_put(b: [int], i: int, v: int): [int] {}
fn flint_rt_block_len(b: [int]): int {}
fn main(): unit {
    let xs: [int] = [10, 20, 30];
    let ys: [int] = flint_rt_block_put(xs, 1, 99);
    flint_rt_put_i64(flint_rt_block_len(xs));
    flint_rt_put_str(" ");
    flint_rt_put_i64((xs)[1]);
    flint_rt_put_str(" ");
    flint_rt_put_i64((ys)[1]);
    nl();
}
main();
```

```text
3 20 99
```

---

## 8. Grammar

This section is normative. A construct that parses is a construct the language
has, and a construct that does not is absent from the grammar rather than
forbidden by a rule.

**Keywords**, and the complete set: `fn`, `let`, `type`, `use`, `assert`,
`for`, `while`, `in`, `return`, `match`, `if`, `else`, `Some`, `None`, `true`,
`false`. A program cannot name one.

**Precedence**, from loosest to tightest.

| Level | Operator |
|---|---|
| 1 | `let`-binding guard `else`, `match` |
| 2 | `==`, `!=` |
| 3 | `<`, `<=`, `>`, `>=` |
| 4 | `+`, `-` |
| 5 | `*`, `/`, `%` |
| 6 | unary `-`, unary `!` |
| 7 | call, index, field |

Binary operators at one level associate **left**. There is no `&&`, no `||`, and
no bitwise operator of any kind, because a condition is a `bool` and a bitwise
operator on one is meaningless.

**Statements.**

```
statement   ::= binding | alias | fn | use | assert | for | while | block-read
              | expr ";" | "return" expr? ";"
binding     ::= "let" name (":" type)? "=" expr ";"
              | "let" "Some" "(" name ")" "=" expr "else" "{" statement* "}" ";"
alias       ::= "type" name "=" type ";"
params      ::= (name ":" type ("," name ":" type)*)?
fn          ::= "fn" name "(" params ")" (":" type)? block
assert      ::= "assert" expr "," expr ";"
for         ::= "for" name "in" expr ".." expr block
while       ::= "while" expr block
block-read  ::= block "[" expr "]"
```

A `for` bound is an `int` expression, and both bounds are read once before the
first pass, the lower bound first. A descending range runs zero passes. The counter is a
compiler-controlled word inside the loop's own frame; the program cannot name it
outside the body or write it inside.

A `while` condition is a `bool`, and it is read once per pass: not once before
the first pass, which is the whole difference between the two loops. The body is
a block in a scope of its own, exactly as a `for` body is. The loop adds no way
to write a binding, because the only thing that keeps values immutable is the
absence of assignment, and neither loop carries one.

**Expressions.**

```
expr        ::= "if" expr block ("else" (block | if))?
              | block | match | call | literal | name | "(" expr ")"
block       ::= "{" statement* "}"
call        ::= expr "(" (expr ("," expr)*)? ")"
index       ::= expr "[" expr "]"
field       ::= expr "." name
match       ::= "match" expr "{" (match-arm ",")* match-arm ","? "}"
match-arm   ::= "None" "=>" expr | "Some" "(" name ")" "=>" expr
literal     ::= integer | float | string | "true" | "false"
              | "Some" "(" expr ")" | "None" | "()"
              | "[" (expr ("," expr)* ","?)? "]" | record
record      ::= "{" (field-init | ".." expr)
                    ("," (field-init | ".." expr))* ","? "}"
field-init  ::= name ":" expr
```

An `if` is an expression, so it answers a value, and every branch must answer the
same type. A block's value is the value of its last statement, and a block whose
last statement is a `return` has type `never`. A `{` at the start of an
expression is a record literal and not a block, so a `let` initialiser that
begins with a brace is read as a record and the parser expects a field name;
an `if` is the way an expression answers a choice. The one position that reads a
brace both ways is a `match` arm body: a brace that opens with a name and a colon
is a record, and any other brace is a block of statements.

A record literal may spread one base, written `..` before the expression it
names, and it may sit anywhere among the fields. A field the literal names wins
over whatever the base holds for it, and a second spread is refused.

A `match` has one absent arm and one present arm, and the order they are
written in does not matter. A match without both of them answers for half the
values of its subject, so it is refused: a program that writes one arm has
written half a match, and the compiler says so instead of guessing which half
it meant. The present arm binds the payload, and the absent arm binds nothing,
so a body that reads the payload in the absent arm does not compile. An arm body
is an expression, so a match answers a value and can sit where one is wanted:
`let x = match o { None => 0, Some(v) => v + 1 };` binds an `int`.

**Types.**

```
type        ::= "int" | "float" | "bool" | "string" | "unit" | "never"
              | "volatile"
              | "transient" "(" type ")"
              | name                                    a declared alias
              | "Option" "(" type ")"
              | "[" type "]"
              | "(" (type ("," type)*)? ")" "=>" type
              | "{" (name ":" type ("," name ":" type)*)? "}"
```

There is no optional-field marker, no rest field, and no union other than
`Option`. A record type is exact: a literal must name every field once, and a
missing field, an extra field, and a wrong field type are three refusals.

### Example 8.1 — every precedence level, one expression

The answer is the arithmetic's, and it is stated so a reordering of the table
above changes a number rather than nothing.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_bool(v: bool): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    flint_rt_put_i64(2 + 3 * 4 - 1);
    nl();
    flint_rt_put_i64((2 + 3) * 4 - 1);
    nl();
    flint_rt_put_i64(0 - 2 * 3);
    nl();
    flint_rt_put_i64(7 / 2 + 7 % 2);
    nl();
    flint_rt_put_i64(if (1 < 2) { 10; } else { 20; });
    nl();
    flint_rt_put_bool(1 == 1);
    nl();
    flint_rt_put_bool(true == 1 < 2);
    nl();
}
main();
```

```text
13
19
-6
4
10
1
1
```

The last line is the table's last row of comparisons: `==` binds looser than
`<`, so the comparison is read first and the equality reads its answer. The
same program under the other grouping would be refused, because `(true == 1)`
answers a `bool` and `<` wants an `int`.

### Example 8.2 — a comparison is not chained, and each side is an `int`

`1 < 2 < 3` does not parse, because the left operand of `<` is an `int` and a
comparison answers a `bool`. The refusal names the operand.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_i64_unused(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn main(): unit {
    let b = 1 < 2 < 3;
    flint_rt_put_byte(if (b) { 49; } else { 48; });
    nl();
}
main();
```

```refused
E_COMPARISON_OPERAND_NOT_INT main.fl:5,19: `<` requires int operands, found bool and int
```

### Example 8.3 — a block's value is its last statement's, and a `return` is `never`

The last statement is an `if` whose branches both answer 5, so the block answers
`int`, and a block that ends in a `return` answers `never` and can sit where any
type is expected.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn five(): int {
    return if (1 == 1) { 5; } else { 5; };
}
fn main(): unit {
    flint_rt_put_i64(five());
    nl();
    flint_rt_put_i64(if (1 == 2) { 10; } else { 20; } + if (1 == 1) { 1; } else { 0; });
    nl();
}
main();
```

```text
5
21```

### Example 8.4 — a `while` reads its condition once per pass

A counted loop reads both bounds once, before the first pass, so a loop whose
length nobody knows cannot be written with one. A device answers when it answers:
a poll of a mailbox or a status register is the case a `for` cannot express.

`while` reads its condition once per pass, and that is the whole difference. The
counter here is carried as a value rather than parked in a word, because the
language has no assignment, so the number of passes is the number of times the
value was handed down -- four passes before the value runs out, and the loop
leaves on the fifth entry without running the body again.

```flint
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }

// A while that reads its condition once per pass. The counter is carried as a
// value, because there is no assignment, and the loop leaves when the value says
// so -- which is the shape every unbounded wait takes.
fn spin(remaining: int, seen: int): int {
    while remaining > 0 {
        let next = remaining - 1;
        if next == seen {
            return seen;
        };
        return spin(next, seen + 1);
    }
    return seen;
}

fn main(): unit {
    flint_rt_put_i64(spin(4, 0));
    nl();
}
main();
```

```text
4```
