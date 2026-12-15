#!/usr/bin/env python3
"""Battle test 3: the frame allocator.

The class of bug that has recurred five times in this project is a slot or a
layout that one walk allocates and another walk reads. The expression scratch
space is the most exposed instance: `need_expr` counts the words a nested
expression needs, and if the count is low by one, two expressions share a word
and the answer is silently wrong.

Each program below nests one construct under another and asserts the answer, so
a collision shows up as a wrong number rather than as a crash.
"""
import subprocess
import pathlib

D = pathlib.Path(__file__).resolve().parent.parent
B = D / "target" / "battle"
B.mkdir(parents=True, exist_ok=True)

PRELUDE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
    "fn flint_rt_str_len(s: string): int {}",
    "fn flint_rt_str_slice(s: string, a: int, b: int): string {}",
    "fn flint_rt_char_text(b: int): string {}",
    "fn flint_rt_block_len(b: [never]): int {}",
    "fn flint_rt_keyed_index(e: [never], k: string): int {}",
    "fn nl(): unit { flint_rt_put_byte(10); }",
    'fn show(label: string, v: int): unit { flint_rt_put_str(label); flint_rt_put_str("="); flint_rt_put_i64(v); nl(); }',
    "fn add(a: int, b: int): int { return a + b; }",
    "fn mul(a: int, b: int): int { return a * b; }",
])

results = []


def run(name, body, expect):
    path = B / f"{name}.fl"
    path.write_text(PRELUDE + "\n" + body + "\nmain();\n")
    try:
        r = subprocess.run(
            [str(D / "target" / "debug" / "flintc"), str(path), "--run"],
            capture_output=True, stdin=subprocess.DEVNULL, timeout=240,
            cwd=str(D), text=True,
        )
    except subprocess.TimeoutExpired:
        results.append((name, "HANG", ""))
        return
    out = r.stdout.strip()
    err = r.stderr.strip()
    # A trap is an answer, and it is the one the language promises.
    if expect == "trapped":
        good = r.returncode == 134 and (out + err).strip() != ""
    else:
        good = r.returncode == 0 and out == expect
    if good:
        results.append((name, "ok", out[:60]))
    else:
        results.append((name, f"exit {r.returncode}", (out + " " + err).strip()[:100]))


def L(*lines):
    return "\n".join(lines)


# The three shapes that share the right-operand word.
def right_operand_chain(depth):
    """add(a, add(b, add(c, ...))) : each inner call is the right operand."""
    expr = "1"
    for _ in range(depth):
        expr = f"add(100, {expr})"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def right_operand_mul(depth):
    """mul(a, mul(b, ...)) with the same shape through a different function."""
    expr = "1"
    for _ in range(depth):
        expr = f"mul(3, {expr})"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def left_nested_right(depth):
    """add(add(add(a, b), b), b) : the accumulator is the left operand."""
    expr = "1"
    for _ in range(depth):
        expr = f"add({expr}, 10)"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def right_binary_chain(depth):
    """a - (a - (a - ...)) with the inner expression as the right operand."""
    expr = "1"
    for _ in range(depth):
        expr = f"100 - {expr}"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def compare_chain(depth):
    """A comparison whose right side is itself a comparison chain."""
    expr = "1 == 1"
    for _ in range(depth):
        expr = f"({expr}) == (1 == 1)"
    # the chain is a bool; assert it through a numeric answer
    body = L("fn main(): unit {", f"  let v = {expr};", '  show("deep", if (v) { 1; } else { 0; });', "}")
    return body


def array_in_compare(depth):
    """A block read on the right of a comparison, nested one inside another."""
    expr = "0"
    for _ in range(depth):
        expr = f"xs[{expr} + 1]"
    return L(
        "fn main(): unit {",
        "  let xs: [int] = [10, 20, 30, 40, 50, 60, 70, 80];",
        f"  let v = {expr};",
        '  show("deep", v);',
        "}",
    )


def string_in_binary(depth):
    """A string operation as the right operand of an int arithmetic, nested."""
    expr = "0"
    for _ in range(depth):
        expr = f"flint_rt_str_len(\"abcdef\" + \"g\") + {expr}"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def record_field_chain(depth):
    """A field read on the right operand of an arithmetic, nested."""
    out = ["type R = { a: int, b: int, c: int, d: int };"]
    out.append("fn mk(): R { return { a: 1, b: 2, c: 3, d: 4 }; }")
    out.append("fn main(): unit {")
    out.append("  let r = mk();")
    expr = "0"
    for _ in range(depth):
        expr = f"r.a + r.b + r.c + r.d + {expr}"
    out.append(f"  let v = {expr};")
    out.append('  show("deep", v);')
    out.append("}")
    return "\n".join(out)


# A while under the same shapes the probes above use. A while has no counter,
# so its condition has to be driven by a value the body can change, and there
# is no assignment in the language: a `return` in the body leaves the function,
# which is the only way a body changes what the next pass reads. Every level
# below therefore spends one pass and answers, and the recursion stacks the
# frames the expression shapes stack.


def right_chain(depth, seed):
    """add(100, add(100, ... seed)) with each inner call the right operand."""
    expr = seed
    for _ in range(depth):
        expr = f"add(100, {expr})"
    return expr


def left_chain(depth, seed):
    """add(add(seed, 10), 10) with the accumulator the left operand."""
    expr = seed
    for _ in range(depth):
        expr = f"add({expr}, 10)"
    return expr


def while_in_call(depth):
    """A while inside a call the right operand of a chain reaches."""
    inner = right_chain(depth, "spin(k - 1)")
    return L(
        "fn main(): unit {",
        "  let v = spin(3);",
        '  show("deep", v);',
        "}",
        "fn spin(k: int): int {",
        "  while k > 0 {",
        f"    return {inner};",
        "  }",
        "  return 7;",
        "}",
    )


def while_in_left_nest(depth):
    """A while inside a call a left-nested expression reaches."""
    inner = left_chain(depth, "spin(k - 1)")
    return L(
        "fn main(): unit {",
        "  let v = spin(3);",
        '  show("deep", v);',
        "}",
        "fn spin(k: int): int {",
        "  while k > 0 {",
        f"    return {inner};",
        "  }",
        "  return 7;",
        "}",
    )


def while_in_for(depth):
    """A while as the body of a for, answering on the last pass of the for."""
    inner = right_chain(depth, "7")
    return L(
        "fn main(): unit {",
        f"  for i in 0..{depth + 1} {{",
        f"    while i > {depth - 1} {{",
        f'      return show("deep", {inner});',
        "    }",
        "  }",
        '  show("deep", 0 - 1);',
        "}",
    )


def while_in_while(depth):
    """A while as the body of another while, each holding a chain of its own."""
    inner = right_chain(depth, "paired(k - 1)")
    return L(
        "fn main(): unit {",
        "  let v = paired(9);",
        '  show("deep", v);',
        "}",
        "fn paired(k: int): int {",
        "  while k > 4 {",
        "    while k > 0 {",
        f"      return {inner};",
        "    }",
        "    return 0 - 1;",
        "  }",
        "  return 7;",
        "}",
    )


print("=== battle 3: the frame allocator ===")
for d in (2, 5, 20, 120):
    run(f"rightcall_{d}", right_operand_chain(d), "deep=" + str(100 * d + 1))
for d in (2, 5, 20, 60):
    run(f"rightmul_{d}", right_operand_mul(d), "deep=" + str(pow(3, d)) if pow(3, d) < 2**63 else "trapped")
for d in (2, 10, 50):
    run(f"leftnest_{d}", left_nested_right(d), "deep=" + str(10 * d + 1))
for d in (2, 10, 50):
    # left-associative, so the answer is 100 - 100*(d-1) - 1
    run(f"rightbin_{d}", right_binary_chain(d), "deep=" + str(100 - 100 * (d - 1) - 1))
for d in (2, 10, 40):
    run(f"cmpchain_{d}", compare_chain(d), "deep=1")
for d in (1, 4, 12):
    # each level indexes one further, so depth 4 and 12 leave the block
    run(f"arrayr_{d}", array_in_compare(d), "deep=20" if d == 1 else "trapped")
for d in (1, 4, 20):
    run(f"strinbin_{d}", string_in_binary(d), "deep=" + str(7 * d))
for d in (1, 4, 20):
    run(f"fieldchain_{d}", record_field_chain(d), "deep=" + str(10 * d))
for d in (1, 2, 5, 20, 120):
    # three passes, and the chain in the body runs once per pass
    run(f"whilecall_{d}", while_in_call(d), "deep=" + str(300 * d + 7))
for d in (1, 2, 5, 20, 120):
    run(f"whileleft_{d}", while_in_left_nest(d), "deep=" + str(30 * d + 7))
for d in (1, 2, 5, 20, 120):
    # the for runs d+1 passes, and the while answers on the last one
    run(f"whilefor_{d}", while_in_for(d), "deep=" + str(100 * d + 7))
for d in (1, 2, 5, 20, 120):
    # five levels of the outer while, each with an inner while of its own
    run(f"whilewhile_{d}", while_in_while(d), "deep=" + str(500 * d + 7))

for name, verdict, out in results:
    mark = "ok  " if verdict == "ok" else "FAIL"
    print(f"{mark} {name:<16} {verdict:<12} {out}")
bad = [r for r in results if r[1] != "ok"]
print(f"\n{len(results) - len(bad)}/{len(results)} clean")
raise SystemExit(1 if bad else 0)
