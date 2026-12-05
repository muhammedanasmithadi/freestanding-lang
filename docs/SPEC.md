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

Source is UTF-8 text. A token is one of: an identifier, a decimal integer, a
floating literal, a string literal, a keyword, or punctuation. The set of
keywords is closed and small; a program cannot name one.

```
identifier    ::= letter (letter | digit | "_")*
integer       ::= digit+
float         ::= digit+ "." digit*
string        ::= '"' (any byte except '"' and '\') '"'
```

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
---

## 2. Types

A type is one of: `int`, `float`, `bool`, `string`, `unit`, `never`,
`Option(T)`, `[T]`, `{ ... }`, a function type `(T, ...) => T`, or a declared
alias. There is no `any`, no union except `Option`, no intersection, and no
implicit conversion between any two of them.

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
E_WILDCARD_IN_USER_SIGNATURE the program:1,6: parameter 1 of `f` is spelled never, which is the shape a runtime table uses for a word it moves without reading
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

---

## 4. Evaluation order

An expression is evaluated in the order it is written. Both operands of a binary
operator wait in frame words, and the left one is fully evaluated before the
right one begins. A call's arguments are evaluated left to right, and a record
literal's fields in the order they are written.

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

---

## 5. Traps

A trap is a message on the output port and a status. It is never a wrapped
value, never a default, and never a crash the program cannot see. Every trap
exits with status **134**, and the message begins `flint:`.

| Condition | Message |
|---|---|
| Division or remainder by zero | `flint: division by zero` |
| Signed overflow in `+`, `-`, `*`, or unary `-` | `flint: integer overflow` |
| A string index outside the string | `flint: index out of range` |
| An arena allocation that does not fit | `flint: the arena is exhausted` |
| A recursion deeper than the stack floor | `flint: the stack is exhausted` |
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
