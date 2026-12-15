#!/usr/bin/env python3
"""Battle test 1: nesting depth."""
import subprocess
import pathlib

D = pathlib.Path(__file__).resolve().parent.parent
B = D / "target" / "battle"
B.mkdir(parents=True, exist_ok=True)

PRELUDE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
    "fn nl(): unit { flint_rt_put_byte(10); }",
    'fn show(label: string, v: int): unit { flint_rt_put_str(label); flint_rt_put_str("="); flint_rt_put_i64(v); nl(); }',
])

results = []


def run(name, body, expect):
    path = B / f"{name}.fl"
    path.write_text(PRELUDE + "\n" + body + "\nmain();\n")
    try:
        r = subprocess.run(
            [str(D / "target" / "debug" / "flintc"), str(path), "--run"],
            capture_output=True, stdin=subprocess.DEVNULL, timeout=180,
            cwd=str(D), text=True,
        )
    except subprocess.TimeoutExpired:
        results.append((name, "HANG", ""))
        return
    out = r.stdout.strip()
    if r.returncode == 0 and out == expect:
        results.append((name, "ok", out))
    else:
        results.append((name, f"exit {r.returncode}", (r.stdout + r.stderr).strip()[:90]))


def L(*lines):
    return "\n".join(lines)


def nested_records(depth):
    """Record types nested field by field; read the innermost value."""
    out = ["type L0 = { v: int };"]
    for d in range(1, depth):
        out.append(f"type L{d} = {{ n: L{d - 1}, w: int }};")
    out.append("fn build(): int {")
    out.append("  let e0: L0 = { v: 7 };")
    for d in range(1, depth):
        out.append(f"  let e{d}: L{d} = {{ n: e{d - 1}, w: {d} }};")
    read = f"e{depth - 1}"
    for _ in range(depth - 1):
        read = f"({read}).n"
    out.append(f"  return ({read}).v;")
    out.append("}")
    out.append('fn main(): unit { show("deep", build()); }')
    return "\n".join(out)


def nested_field_reads(depth):
    out = ["type R0 = { v: int };"]
    for d in range(1, depth):
        out.append(f"type R{d} = {{ n: R{d - 1} }};")
    out.append("fn build(): int {")
    out.append("  let r0: R0 = { v: 41 };")
    for d in range(1, depth):
        out.append(f"  let r{d}: R{d} = {{ n: r{d - 1} }};")
    read = f"r{depth - 1}"
    for _ in range(depth - 1):
        read = f"({read}).n"
    out.append(f"  return ({read}).v;")
    out.append("}")
    out.append('fn main(): unit { show("deep", build()); }')
    return "\n".join(out)


def nested_if_arms(depth):
    expr = "1"
    for _ in range(depth):
        expr = f"if (1 == 1) {{ {expr} }} else {{ 0 }}"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def nested_calls(depth):
    expr = "0"
    for _ in range(depth):
        expr = f"f({expr})"
    return L("fn f(x: int): int { return x; }",
             "fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def nested_ops_expr(depth):
    e = "1"
    for _ in range(depth):
        e = e + " * 2 + 3 - 4"
    return e

def nested_parens(depth):
    expr = "0"
    for _ in range(depth):
        expr = f"({expr} + 1)"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def nested_matches(depth):
    expr = "0"
    for _ in range(depth):
        expr = f"match Some({expr}) {{ None => 0, Some(v) => v }}"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


def nested_ops(depth):
    """A single arithmetic expression with operators at every precedence level."""
    expr = "1"
    for d in range(depth):
        expr = f"{expr} * 2 + 3 - 4"
    return L("fn main(): unit {", f"  let v = {expr};", '  show("deep", v);', "}")


print("=== battle 1: nesting depth ===")
for d in (5, 10, 20, 40):
    run(f"records_{d}", nested_records(d), "deep=7")
for d in (5, 20, 40):
    run(f"fieldreads_{d}", nested_field_reads(d), "deep=41")
for d in (10, 50, 120):
    run(f"ifarms_{d}", nested_if_arms(d), "deep=1")
for d in (20, 60, 120):
    run(f"calls_{d}", nested_calls(d), "deep=0")
for d in (20, 100, 300):
    run(f"parens_{d}", nested_parens(d), f"deep={d}")
for d in (3, 10, 30):
    run(f"matches_{d}", nested_matches(d), "deep=0")
for d in (20, 100, 400):
    run(f"ops_{d}", nested_ops(d), "deep=" + str(eval(nested_ops_expr(d))))

for name, verdict, out in results:
    mark = "ok  " if verdict == "ok" else "FAIL"
    print(f"{mark} {name:<16} {verdict:<12} {out}")
bad = [r for r in results if r[1] != "ok"]
print(f"\n{len(results) - len(bad)}/{len(results)} clean")
raise SystemExit(1 if bad else 0)
