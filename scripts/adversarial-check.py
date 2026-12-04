#!/usr/bin/env python3
"""The adversarial-input bar.

A parser meets text no program should write. Each probe must be answered: refused
with a diagnostic, accepted, or trapped. A crash and a hang are the only failures,
because the language promises a named diagnostic rather than a process that dies.
"""
import subprocess
import pathlib
import sys
import tempfile

D = pathlib.Path(__file__).resolve().parent.parent
DRIVER = D / "target" / "debug" / "flintc"

PRELUDE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
    "fn nl(): unit { flint_rt_put_byte(10); }",
])

# Each probe is a body written after the prelude.
PROBES = [
    ("unterminated_string", 'fn main(): unit { let s = "abc; }'),
    ("unterminated_comment", "fn main(): unit { /* never closed\n let x = 1; }"),
    ("bad_escape", 'fn main(): unit { let s = "a\\qb"; }'),
    ("deep_parens", "fn main(): unit { let x = " + "(" * 400 + "1" + ")" * 400 + "; }"),
    ("deep_add", "fn main(): unit { let x = " + "1 + " * 2000 + "1; }"),
    ("huge_int", "fn main(): unit { let x = 999999999999999999999999999999; }"),
    ("huge_float", "fn main(): unit { let x = 1e400; }"),
    ("empty_file", ""),
    ("only_comment", "// nothing else"),
    ("only_semicolon", ";"),
    ("unclosed_brace", "fn main(): unit { let x = 1;"),
    ("unclosed_bracket", "fn main(): unit { let xs: [int] = [1, 2; }"),
    ("double_keyword", "fn main(): unit { let let = 1; }"),
    ("emoji_ident", "fn λ(): int { return 1; }"),
    ("long_string", 'fn main(): unit { let s = "' + "a" * 100000 + '"; }'),
    ("deep_record", "fn main(): unit { let r = " + "{ a: " * 200 + "1" + " }" * 200 + "; }"),
    ("many_arms", "fn main(): unit { let x = " + "if (true) { 1 } else " * 200 + "{ 0 }; }"),
    ("bad_type", "fn main(): unit { let x: NoSuchType = 1; }"),
    ("just_eof", "fn main(): unit {"),
    ("crlf", "fn main(): unit {\r\n  let x = 1;\r\n}\r\nmain();\r\n"),
]


def main():
    subprocess.run(["cargo", "build", "-q", "-p", "flintc"], cwd=str(D), capture_output=True)
    bad = 0
    for name, body in PROBES:
        with tempfile.TemporaryDirectory(dir=str(D / "target")) as tmp:
            path = pathlib.Path(tmp) / f"{name}.fl"
            path.write_text(PRELUDE + "\n" + body + "\n")
            try:
                r = subprocess.run([str(DRIVER), str(path), "--run"], capture_output=True,
                                   stdin=subprocess.DEVNULL, timeout=300,
                                   cwd=str(D), text=True)
            except subprocess.TimeoutExpired:
                print(f"HANG {name}")
                bad += 1
                continue
        st = r.returncode
        out = (r.stdout + r.stderr).strip().split("\n")[0][:50]
        # Answered: refused, accepted, or trapped. Anything else is a crash.
        if st in (0, 1, 134) and (st == 0 or out != ""):
            verdict = "ok  "
        else:
            verdict = "CRASH"
            bad += 1
        print(f"{verdict} {name:<22} exit {st:<4} {out}")
    print()
    if bad == 0:
        print(f"PASS {len(PROBES)} adversarial inputs answered, none crashed")
        print("all checks pass")
        return 0
    print(f"{bad} of {len(PROBES)} inputs crashed or hung")
    return 1


if __name__ == "__main__":
    raise SystemExit(main())