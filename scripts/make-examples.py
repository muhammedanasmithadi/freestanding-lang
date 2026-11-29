#!/usr/bin/env python3
"""Write the codegen example bodies on top of one shared prelude."""

import pathlib

PRELUDE = """fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_bool(v: bool): unit {}
fn flint_rt_put_str(s: string): unit {}

fn nl(): unit { flint_rt_put_byte(10); }
fn label(s: string): unit { flint_rt_put_str(s); flint_rt_put_str("="); }
fn yes(b: bool): unit { flint_rt_put_bool(b); nl(); }
fn show(s: string, v: int): unit { label(s); flint_rt_put_i64(v); nl(); }
fn words(s: string): unit { flint_rt_put_str(s); nl(); }
"""

BODIES = {
    "arithmetic": """
let a = 7;
let b = 3;
show("a+b", a + b);
show("a-b", a - b);
show("a*b", a * b);
show("a/b", a / b);
show("a%b", a % b);
show("neg(neg)", -(-a));
""",
    "precedence": """
show("1+2*3", 1 + 2 * 3);
show("(1+2)*3", (1 + 2) * 3);
show("2*3+4*5", 2 * 3 + 4 * 5);
show("10-2-3", 10 - 2 - 3);
show("20/3/2", 20 / 3 / 2);
show("2+3*4-6/2+8%3", 2 + 3 * 4 - 6 / 2 + 8 % 3);
""",
    "division_by_zero": """
let z = 0;
show("before", 1);
show("quotient", 12 / z);
""",
    "remainder_by_zero": """
show("before", 1);
show("rest", 12 % 0);
""",
    "overflow_add": """
show("before", 1);
show("sum", 9223372036854775807 + 1);
""",
    "overflow_mul": """
show("before", 1);
show("product", 4611686018427387904 * 2);
""",
    "overflow_sub": """
let m = 0 - 9223372036854775807 - 1;
show("before", 1);
show("difference", m - 1);
""",
    "comparisons": """
let a = 3;
let b = 5;
words("3<5"); yes(a < b);
words("5<3"); yes(b < a);
words("3<=3"); yes(a <= a);
words("5<=3"); yes(b <= a);
words("5>3"); yes(b > a);
words("3>5"); yes(a > b);
words("5>=5"); yes(b >= b);
""",
    "equality": """
let a = 2;
let b = 2;
let c = 3;
words("2==2"); yes(a == b);
words("2!=2"); yes(a != b);
words("2==3"); yes(a == c);
words("2!=3"); yes(a != c);
words("true==true"); yes(true == true);
words("true!=false"); yes(true != false);
""",
    "not_operator": """
words("!true"); yes(!true);
words("!false"); yes(!false);
words("!!true"); yes(!!true);
words("!(1==2)"); yes(!(1 == 2));
words("!(1<2)"); yes(!(1 < 2));
""",
    "let_inference": """
let x = 5;
let y = x * 2;
let z = y + x;
show("x", x);
show("y", y);
show("z", z);
""",
    "let_annotation": """
let x: int = 5;
let name: string = "annotated";
show("x", x);
words(name);
""",
    "shadowing": """
let x = 1;
let inner = if true { let x = 100; x + 1 } else { 0 };
show("outer", x);
show("inner", inner);
""",
    "records": """
type Point = { x: int, y: int };
let p: Point = { x: 3, y: 4 };
show("x", p.x);
show("y", p.y);
""",
    "nested_records": """
type Inner = { a: int, b: int };
type Outer = { i: Inner, tail: int };
let o: Outer = { i: { a: 1, b: 2 }, tail: 9 };
show("a", o.i.a);
show("b", o.i.b);
show("tail", o.tail);
""",
    "field_access": """
type Nested = { z: int };
let p = { x: 1, y: { z: 9 } };
show("x", p.x);
show("z", p.y.z);
""",
    "if_chain": """
fn classify(n: int): string {
    if n < 0 {
        return "negative";
    } else if n == 0 {
        return "zero";
    } else {
        return "positive";
    }
}
words(classify(-4));
words(classify(0));
words(classify(7));
""",
    "call_zero_args": """
fn answer(): int { return 42; }
show("answer", answer());
""",
    "call_one_arg": """
fn double(n: int): int { return n * 2; }
show("double(21)", double(21));
show("double(0)", double(0));
""",
    "call_six_args": """
fn total(a: int, b: int, c: int, d: int, e: int, f: int): int {
    return a + b + c + d + e + f;
}
show("total", total(1, 2, 3, 4, 5, 6));
""",
    "recursion": """
fn fact(n: int): int {
    if n <= 1 {
        return 1;
    } else {
        return n * fact(n - 1);
    }
}
show("5!", fact(5));
show("10!", fact(10));
""",
    "string_literal": """
words("a string literal");
words("with \\"quotes\\" and a \\\\ backslash");
""",
    "bool_print": """
let flag = 1 < 2;
yes(flag);
yes(!flag);
yes(3 * 3 == 9);
""",
    "function_value": """
fn double(n: int): int { return n * 2; }
let g = double;
show("g(21)", g(21));
""",
    "nested_function": """
fn outer(): int {
    let x = 5;
    fn inner(): int { return x; }
    return inner();
}
show("outer", outer());
""",
    "outer_scope": """
let base = 7;
fn get(): int { return base; }
fn mid(): int {
    let extra = 100;
    fn deep(): int { return base + extra; }
    return deep();
}
show("get", get());
show("mid", mid());
""",
    "let_annotation_record": """
type Point = { x: int, y: int };
let origin: Point = { x: 0, y: 0 };
let moved: Point = { x: 3, y: 5 };
show("x", moved.x);
show("y", moved.y);
show("origin_x", origin.x);
""",
}


def main() -> int:
    root = pathlib.Path(__file__).resolve().parent.parent / "examples" / "codegen"
    root.mkdir(parents=True, exist_ok=True)
    names = []
    for name, body in BODIES.items():
        (root / f"{name}.fl").write_text(PRELUDE + "\n" + body.lstrip("\n"))
        names.append(name)
    print(f"wrote {len(names)} programs to {root}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
