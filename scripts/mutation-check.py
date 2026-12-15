#!/usr/bin/env python3
"""Battle test 5: mutation.

The language says nothing changes except a loop counter, which the program cannot
name or write. This suite writes every shape a mutation could take and demands the
compiler refuse it. A shell that compiles to a no-op is worse than one that is
refused, because the program believes it changed something.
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
    "fn nl(): unit { flint_rt_put_byte(10); }",
])

results = []


def probe(name, body, want_status):
    """want_status 1 means refused; 0 means it runs."""
    path = B / f"mut_{name}.fl"
    path.write_text(PRELUDE + "\n" + body + "\nmain();\n")
    try:
        r = subprocess.run(
            [str(D / "target" / "debug" / "flintc"), str(path), "--run"],
            capture_output=True, stdin=subprocess.DEVNULL, timeout=60,
            cwd=str(D), text=True,
        )
    except subprocess.TimeoutExpired:
        results.append((name, "HANG", ""))
        return
    st = r.returncode
    out = (r.stdout + r.stderr).strip().split("\n")[0][:70]
    # A refused program is any nonzero exit carrying a diagnostic.
    refused = st != 0 and out.startswith(("E_", "/"))
    if want_status == 1:
        ok = refused
        verdict = "ok  " if ok else "LEAK"
    else:
        ok = st == 0
        verdict = "ok  " if ok else "FAIL"
    results.append((name, verdict, out))


# Every spelling an assignment could take.
probe("assign_int", "fn main(): unit { let x = 1; x = 2; }", 1)
probe("assign_field", "fn main(): unit { let r = { a: 1 }; r.a = 2; }", 1)
probe("assign_index", "fn main(): unit { let xs: [int] = [1]; xs[0] = 2; }", 1)
probe("aug_assign", "fn main(): unit { let x = 1; x += 1; }", 1)
probe("inc_dec", "fn main(): unit { let x = 1; x++; }", 1)
probe("rebind", "fn main(): unit { let x = 1; let x = 2; }", 1)
probe("assign_in_fn", "fn f(x: int): unit { x = 2; }\nfn main(): unit { f(1); }", 1)
probe("assign_param", "fn f(x: int): unit { let y = x; y = 3; }\nfn main(): unit { f(1); }", 1)
probe("assign_in_loop", "fn main(): unit { let s = \"x\"; for i in 0..2 { s = s + \"y\"; }; }", 1)
probe("assign_in_if", "fn main(): unit { let x = 1; if (true) { x = 2; } else { }; }", 1)
probe("assign_in_match", "fn main(): unit { let x = 1; match Some(1) { None => 0, Some(v) => x = 2 }; }", 1)
probe("assign_string", "fn main(): unit { let s = \"a\"; s = \"b\"; }", 1)
probe("assign_plus_eq_field", "fn main(): unit { let r = { a: 1 }; r.a += 1; }", 1)

# The one place the language allows anything to change.
probe("loop_counter_readable", "fn main(): unit { for i in 0..3 { flint_rt_put_i64(i); nl(); }; }", 0)
probe("loop_counter_not_writable", "fn main(): unit { for i in 0..3 { i = 9; }; }", 1)
probe("loop_counter_shadow", "fn main(): unit { for i in 0..3 { let i = 99; }; }", 0)

# Shadowing must not leak outward, which is the aliasing question.
probe("shadow_in_then_scope", "fn main(): unit { let x = 1; if (true) { let x = 2; } else { }; flint_rt_put_i64(x); nl(); }", 0)
probe("shadow_in_then", "fn main(): unit { let x = 1; if (true) { let x = 2; } else { }; flint_rt_put_i64(x); nl(); }", 0)
probe("shadow_in_match_arm", "fn main(): unit { let x = 1; match Some(1) { None => 0, Some(v) => { let v = 9; 0; } }; flint_rt_put_i64(x); nl(); }", 0)
probe("let_does_not_escape_branch", "fn main(): unit { if (true) { let inner = 5; } else { }; flint_rt_put_i64(inner); nl(); }", 1)

print("=== battle 5: mutation ===")
for name, verdict, out in results:
    print(f"{verdict} {name:<26} {out}")
bad = [r for r in results if r[1] != "ok  "]
print(f"\n{len(results) - len(bad)}/{len(results)} closed as intended")
raise SystemExit(1 if bad else 0)
