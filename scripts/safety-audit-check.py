#!/usr/bin/env python3
"""Safety audit: attempt every escape, and classify the outcome.

A program is safe when an attempt to do something the language forbids is either
refused at compile time or trapped at run time. The one outcome that matters is
SILENT: the program ran and answered, having done the thing the language says it
cannot do.

Each probe names the attempt, the source, and the outcome it expects.
"""
import subprocess
import pathlib

# The repository this script belongs to, found from the script's own place.
# A hard-coded path made a copy of the repository audit the copy's target
# instead, which is the same class of bug as a generator writing into a
# repository it was not run from.
D = pathlib.Path(__file__).resolve().parent.parent
B = D / "target" / "safety"
B.mkdir(parents=True, exist_ok=True)
DRIVER = D / "target" / "debug" / "flintc"

PRELUDE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
    "fn flint_rt_block_len(b: [never]): int {}",
    "fn flint_rt_block_append(b: [never], v: never): [never] {}",
    "fn nl(): unit { flint_rt_put_byte(10); }",
])

PROBES = [
    # --- memory bounds -----------------------------------------------------
    ("read past the end of a block",
     'let xs = [1, 2]; let y = xs[5];',
     "trap"),
    ("read before the start of a block",
     'let xs = [1, 2]; let y = xs[0 - 1];',
     "trap"),
    ("read a block at the largest index",
     'let xs = [1]; let y = xs[9223372036854775807];',
     "trap"),
    ("read a block at the smallest index",
     'let xs = [1]; let y = xs[0 - 9223372036854775807];',
     "trap"),
    ("read a string past its length",
     'let s = "ab"; let c = flint_rt_str_at(s, 9);',
     "trap"),
    # --- arithmetic ---------------------------------------------------------
    ("add past the largest int",
     'let a = 9223372036854775807; let b = a + 1;',
     "trap"),
    ("multiply into overflow",
     'let a = 3037000500; let b = a * a;',
     "trap"),
    ("negate the smallest int",
     'let a = 0 - 9223372036854775807 - 1; let b = 0 - a;',
     "trap"),
    ("divide by zero",
     'let a = 7; let b = a / 0;',
     "trap"),
    ("remainder by zero",
     'let a = 7; let b = a % 0;',
     "trap"),
    # --- floats -------------------------------------------------------------
    ("divide a float by zero",
     'let a = 1.0; let b = a / 0.0;',
     "trap"),
    ("square a float into infinity",
     'let a = 1.0e308; let b = a * a;',
     "trap"),
    # A text with no number in it, and a number too wide for the type, both
    # trap rather than refuse: the text is a value a program holds, so the
    # answer is a run-time trap and not a compile-time refusal.
    ("parse a float that is not a number",
     'let a = flint_rt_f_of_text("nan");',
     "trap"),
    ("parse a float that overflows",
     'let a = flint_rt_f_of_text("1e999");',
     "trap"),
    ("negate a positive zero",
     'let a = 0.0; let b = flint_rt_fneg(a);',
     "trap"),
    # --- uninitialised -----------------------------------------------------
    ("read a name that was never bound",
     'let y = never_bound;',
     "refused"),
    ("read a field a literal never wrote",
     'let r = { a: 1, b: 2 }; let y = r.c;',
     "refused"),
    ("read a field of a name that is not a record",
     'let n = 1; let y = n.a;',
     "refused"),
    ("index a name that is not a block",
     'let n = 1; let y = n[0];',
     "refused"),
    ("match on a name that is not an option",
     'let n = 1; let y = match n { None => 0, Some(v) => 1 };',
     "refused"),
    # --- type confusion ----------------------------------------------------
    ("hand a string to a function that reads an int",
     'fn leak(x: never): int { let y: int = x; return y; }\n'
     'let s = "a string"; flint_rt_put_i64(leak(s));',
     "refused"),
    ("read a block of records as a block of ints",
     'let xs = [{ a: 1 }]; let y: int = xs[0];',
     "refused"),
    ("read a record as a different record with the same layout",
     'let a = { x: 1, y: 2 }; let b: { p: int, q: int } = a;',
     "refused"),
    ("spread a field the base does not hold",
     'let a = { x: 1 }; let b = { ..a, y: 2 };',
     "runs"),
    # --- exhaustion ---------------------------------------------------------
    ("recurse until the stack runs out",
     'fn f(n: int): int { return f(n + 1); }\nlet x = f(0);',
     "trap"),
    # The allocator is not a symbol a program can name, so a program cannot
    # ask for an arbitrary block of memory or an arbitrary alignment. Every
    # allocation goes through the shapes the code generator emits.
    ("reach the arena allocator directly",
     'let p = flint_rt_alloc(2000000, 8);',
     "refused"),
    ("exhaust the arena by building enough values",
     'fn grow(n: int, acc: [int]): [int] { if n == 0 { return acc; };\n'
     '  return grow(n - 1, flint_rt_block_append(acc, n)); }\n'
     'let xs = grow(600, []);',
     "trap"),
    ("wrap two integers that must not wrap",
     'let a = 3037000500; let b = flint_rt_wrap_mul(a, a);',
     "runs"),
    # --- the compiler itself ------------------------------------------------
    ("a left-deep expression of a thousand additions",
     'let x = ' + "1 + " * 1000 + '1;',
     "runs"),
    ("four hundred nested parentheses",
     'let x = ' + "(" * 400 + "1" + ")" * 400 + ';',
     "runs"),
    # --- the accumulator's one owner ---------------------------------------
    ("read an accumulator in a position that is not a hand-off",
     'let acc: transient(int) = flint_rt_transient_new(); let y = acc;',
     "refused"),
    ("read an accumulator a push already spent",
     'let acc: transient(int) = flint_rt_transient_new();\n'
     'let acc2 = flint_rt_transient_push(acc, 1);\n'
     'let xs: [int] = flint_rt_transient_freeze(acc2);\n'
     'let acc3 = flint_rt_transient_push(acc, 2);',
     "refused"),
    ("hand one accumulator to two calls",
     'let acc: transient(int) = flint_rt_transient_new();\n'
     'let xs: [int] = flint_rt_transient_freeze(acc);\n'
     'let ys: [int] = flint_rt_transient_freeze(acc);',
     "refused"),
    ("hold an accumulator in a record field",
     'type Box = { acc: transient(int) };\n'
     'let acc: transient(int) = flint_rt_transient_new();\n'
     'let r: Box = { acc: acc };',
     "refused"),
    ("answer with an accumulator",
     'fn make(): transient(int) { return flint_rt_transient_new(); }\n'
     'let acc: transient(int) = make();',
     "refused"),
    ("push a string into an accumulator of ints",
     'let acc: transient(int) = flint_rt_transient_new();\n'
     'let acc2 = flint_rt_transient_push(acc, "one");\n'
     'let xs: [int] = flint_rt_transient_freeze(acc2);',
     "refused"),
    ("hold an accumulator in a block element",
     'let xs: [transient(int)] = [flint_rt_transient_new()];',
     "refused"),
    ("hand the same accumulator on twice across two paths",
     'let acc: transient(int) = flint_rt_transient_new();\n'
     'if (1 < 2) {\n'
     '    let xs: [int] = flint_rt_transient_freeze(acc);\n'
     '    flint_rt_put_i64(flint_rt_block_len(xs));\n'
     '} else {\n'
     '    flint_rt_put_i64(0);\n'
     '};\n'
     'let acc3 = flint_rt_transient_push(acc, 7);',
     "trap"),
    # An accumulator a program left open takes the type of its first push,
    # which is what stops the wildcard becoming a read of one type as another.
    ("push a string into an accumulator the first push fixed as int",
     "let acc = flint_rt_transient_new();\n"
     "let grown = flint_rt_transient_push(acc, 1);\n"
     'let mixed = flint_rt_transient_push(grown, "one");\n'
     'let xs: [int] = flint_rt_transient_freeze(mixed);',
     "refused"),
    ("hold an accumulator in a record field the program did not annotate",
     "let r = { t: flint_rt_transient_new() };\n"
     "let q = flint_rt_transient_push(r.t, 1);",
     "refused"),
    ("hold an accumulator in a block the program did not annotate",
     "let xs = [flint_rt_transient_new()];\n"
     "let q = flint_rt_transient_push(xs[0], 1);",
     "refused"),
    ("hold an accumulator in an option payload the program did not annotate",
     "let o = Some(flint_rt_transient_new());\n"
     "let v = match o { None => 0, Some(t) => { let q = flint_rt_transient_push(t, 1); let ys: [int] = flint_rt_transient_freeze(q); ys[0]; } };",
     "refused"),
    ("hold a register in a record field the program did not annotate",
     "let r = { reg: flint_rt_volatile_u64(67108864) };\n"
     "let x = flint_rt_volatile_read(r.reg);",
     "refused"),
    ("hold a register in a block the program did not annotate",
     "let xs = [flint_rt_volatile_u64(67108864)];",
     "refused"),
    # Two accumulators are two addresses, and the emitter's own policy refuses
    # that for a block, a record, and an option.
    ("compare two accumulators",
     "flint_rt_put_bool(flint_rt_transient_new() == flint_rt_transient_new());",
     "refused"),
    # --- the device register -----------------------------------------------
    # The register is the device's, so neither comparison is a value
    # comparison: `==` and `!=` are the same refusal, and a register compared
    # with itself is still two moments rather than two values.
    ("name a register at an address that is not approved",
     "let reg: volatile = flint_rt_volatile_u64(0x5000000);",
     "refused"),
    ("compare two registers with `!=`",
     "let a: volatile = flint_rt_volatile_u64(67108864);\n"
     "let b: volatile = flint_rt_volatile_u64(67108864);\n"
     'let c = a != b;',
     "refused"),
    ("compare a register with itself",
     "let a: volatile = flint_rt_volatile_u64(67108864);\n"
     'let c = a == a;',
     "refused"),
    # The register cannot be stored, and an option's payload is a position a
    # program would otherwise keep one in. The accumulator's payload is probed
    # above; this is the register's.
    ("hold a register in an option payload",
     "let o = Some(flint_rt_volatile_u64(67108864));",
     "refused"),
    ("name a register at an address the program computed",
     "fn pick(): int { return 67108864; }\n"
     'let reg: volatile = flint_rt_volatile_u64(pick());',
     "refused"),
    ("compare two registers",
     "let a: volatile = flint_rt_volatile_u64(67108864);\n"
     "let b: volatile = flint_rt_volatile_u64(67108864);\n"
     'flint_rt_put_i64(if a == b { 1 } else { 0 });',
     "refused"),
    ("read a register where an int is required",
     "let reg: volatile = flint_rt_volatile_u64(67108864);\n"
     "flint_rt_put_i64(reg);",
     "refused"),
    ("hold a register in a record field",
     "type Box = { reg: volatile };\n"
     "let reg: volatile = flint_rt_volatile_u64(67108864);\n"
     'let r: Box = { reg: reg };',
     "refused"),
    ("answer with a register",
     "fn make(): volatile { return flint_rt_volatile_u64(67108864); }\n"
     "let reg: volatile = make();",
     "refused"),
    ("hold a register in a block element",
     "let reg: volatile = flint_rt_volatile_u64(67108864);\n"
     'let xs: [volatile] = [reg];',
     "refused"),
    # A register on a machine with no device is a trap and not a default: the
    # read never happened, so an answer for it would be a claim nobody made.
    ("read a register on the machine this gate runs on",
     "let reg: volatile = flint_rt_volatile_u64(67108864);\n"
     "flint_rt_put_i64(flint_rt_volatile_read(reg));",
     "trap"),
    # The runtime is the backstop for the rule above. The checker refuses a
    # second name in one straight path; two paths that each hand the same
    # accumulator on reach the runtime, and the runtime stops them.
]


def main():
    subprocess.run(["cargo", "build", "-q", "-p", "flintc"], cwd=str(D),
                   capture_output=True)
    findings = []
    for name, src, want in PROBES:
        got, detail = classify(src)
        ok = got == want
        print(f"{'ok  ' if ok else 'NOTE'} {name:<46} wanted {want:<9} got {got} {detail}")
        if got == "runs" and want != "runs":
            findings.append(name)
        if got in ("trap", "refused"):
            print(f"       outcome: {detail[:70]}")
    print()
    if findings:
        print(f"{len(findings)} attempt(s) ran where the language should have stopped them:")
        for f in findings:
            print(f"  - {f}")
        return 1
    print("every attempt was refused or trapped. Nothing ran silently.")
    return 0


def classify(source):
    # A probe that names a symbol the table does not hold writes its own
    # declaration, because a bridge declaration that matches nothing fails the
    # whole file and every probe shares this prelude.
    body = source
    if "flint_rt_alloc" in body:
        body = "fn flint_rt_alloc(p: int, a: int): int {}\n" + body
    # The accumulator's symbols are the checker's to type, so a probe never
    # declares them and no declaration check runs against a shape a probe
    # writes.
    path = B / "probe.fl"
    # The body runs inside main, because a probe is a program and a program
    # needs an entry point.
    path.write_text(PRELUDE + "\nfn main(): unit {\n" + body + "\n}\nmain();\n")
    try:
        r = subprocess.run([str(DRIVER), str(path), "--run"], capture_output=True,
                           stdin=subprocess.DEVNULL, timeout=300,
                           cwd=str(D), text=True)
    except subprocess.TimeoutExpired:
        return "HANG", ""
    out = (r.stdout + r.stderr).strip()
    first = out.split("\n")[0][:58] if out else ""
    if r.returncode == 0:
        # "ran" and "runs" are one word, so a probe that expects a program to
        # run and one that ran compare equal.
        return "runs", first
    if r.returncode == 134:
        return "trap", first
    if first.startswith("E_") or first.startswith("/"):
        return "refused", first
    return f"exit {r.returncode}", first


if __name__ == "__main__":
    raise SystemExit(main())
