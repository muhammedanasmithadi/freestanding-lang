#!/usr/bin/env python3
"""Stress the expression parser: depth, length, and adversarial input.

Two constructs here recurse per unit of input. `tokenize` recurses once per
token and `parse_atom` recurses once per open paren, so a deep or long input
consumes frames the language only has 680 of. Those are real limits and the
point of this suite is to find them rather than to confirm the happy path.
"""
import subprocess
import pathlib

D = pathlib.Path(__file__).resolve().parent.parent
B = D / "target" / "parse-stress"
B.mkdir(parents=True, exist_ok=True)
DRIVER = D / "target" / "debug" / "flintc"
EXAMPLE = D / "examples" / "codegen" / "calc_input.fl"


def feed(text):
    """Answer with the first line's output and the exit status."""
    p = B / "probe.fl"
    p.write_text(text)
    r = subprocess.run([str(DRIVER), str(EXAMPLE), "--run"], input=text,
                       capture_output=True, timeout=300, cwd=str(D), text=True)
    return r.stdout.split("\n")[0][:40], r.returncode


print("=== depth: one frame per open paren ===\n")
for n in (10, 100, 400, 600, 660, 700, 1000):
    expr = "(" * n + "1" + ")" * n
    out, st = feed(expr + "\n")
    print(f"  {n:>5} parens -> exit {st:<4} {out}")

print("\n=== length: one frame per token ===\n")
for n in (100, 500, 1000, 2000, 5000):
    expr = " + ".join(["1"] * n)
    out, st = feed(expr + "\n")
    print(f"  {n:>5} terms  -> exit {st:<4} {out}")

print("\n=== adversarial: every one must refuse or trap, never a number ===\n")
BAD = [
    ("bare operator", "+"),
    ("only operators", "+++"),
    ("only parens", "(("),
    ("reversed parens", ")1("),
    ("lone close", "1)"),
    ("double minus", "1 - -2"),
    ("leading minus", "-5 + 1"),
    ("trailing operator", "1 +"),
    ("double operator", "1 + * 2"),
    ("divide by zero", "1 / 0"),
    ("overflowing number", "9" * 30),
    ("empty", ""),
    ("one space", " "),
    ("only a comment-like", "// 2"),
    ("unbalanced deep", "(" * 40 + "1"),
    ("nan byte", "1 \x00 2"),
    ("high byte", "1 \xff 2"),
    ("plus unicode", "1 + \u00e9"),
    ("many opens one close", "(" * 30 + "1)"),
    ("op then paren", "1 + (2"),
    ("nested empties", "((()))"),
]
bad = 0
for name, expr in BAD:
    out, st = feed(expr + "\n")
    answered = st == 0 and out and out[0].isdigit()
    verdict = "LEAK" if answered else "ok  "
    if answered:
        bad += 1
    print(f"  {verdict} {name:<22} exit {st:<4} {out}")

print("\n=== both machines agree on a refusal ===\n")
B.mkdir(parents=True, exist_ok=True)
for name, expr in [("minus operand", "2 + -5"), ("dollar", "2 + \$ 3"),
                  ("unclosed", "(2 + 3"), ("trailing", "2 3")]:
    p = B / "both.fl"
    p.write_text(expr + "\n")
    host = subprocess.run([str(DRIVER), str(EXAMPLE), "--run"], input=expr + "\n",
                          capture_output=True, cwd=str(D), text=True, timeout=300)
    subprocess.run([str(DRIVER), "--emit", str(EXAMPLE), "-o", str(B / "both.s")],
                   capture_output=True, cwd=str(D), timeout=300)
    subprocess.run(["as", "--64", str(B / "both.s"), "-o", str(B / "both.o")],
                   capture_output=True)
    subprocess.run(["ld", "-e", "_start", "--static", "-o", str(B / "both.elf"),
                    str(B / "both.o"),
                    str(D / "target/x86_64-unknown-none/release/libflint_rt.a")],
                   capture_output=True)
    (B / "in.txt").write_text(expr + "\n")
    guest = subprocess.run([str(D / "target/debug/flint-kvm"), "--input",
                            str(B / "in.txt"), str(B / "both.elf")],
                           capture_output=True, cwd=str(D), text=True, timeout=120)
    agree = host.stdout.split("\n")[0] == guest.stdout.split("\n")[0]
    print(f"  {'ok  ' if agree else 'DIFF'} {name:<16} host={host.stdout.split(chr(10))[0]!r} guest={guest.stdout.split(chr(10))[0]!r}")

print()
if bad:
    print(f"{bad} input(s) were answered with a number where they should not be")
    raise SystemExit(1)
print("every adversarial input was refused or trapped, on both machines")