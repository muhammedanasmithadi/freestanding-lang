#!/usr/bin/env python3
"""A differential fuzzer over the Flint emitter.

A program is generated as trees, the same trees are evaluated in Python with
64-bit semantics, and the two answers are compared. Where a tree overflows or
divides by zero the expected answer is the trap the language promises, and the
run must exit 134 rather than printing a number.

The generated programs carry leaf functions with parameters and calls between
the lets, which is the path the frame and the argument-spill changes went
through: live values across a call are what force a spill at all.

Regehr's Csmith found more than four hundred compiler bugs by generating
programs rather than writing them. Flint's gates cover ninety-seven programs
written by hand; this covers the space between them.
"""
import os
import pathlib
import random
import subprocess
import sys
import tempfile

REPO = str(pathlib.Path(__file__).resolve().parent.parent)
DRIVER = os.path.join(REPO, "target/debug/flintc")
PRELUDE = os.path.join(REPO, "examples/design/prelude.fl")
I64_MIN = -(2 ** 63)
I64_MAX = 2 ** 63 - 1
TRAP = "trap"

BIN = ["+", "-", "*", "/", "%"]
CMP = ["<", "<=", ">", ">=", "==", "!="]
LITS = [0, 1, 2, 3, 7, 10, 100, -1, -5, 1000, 65536]


def div_trunc(a, b):
    q = abs(a) // abs(b)
    return -q if (a < 0) != (b < 0) else q


# ---------------------------------------------------------------- generation

def gen(rng, depth, vars, funcs):
    """A tree over literals, variables, arithmetic, conditions and calls."""
    choices = ["lit"]
    if vars:
        choices += ["var", "var"]
    if depth > 0:
        choices += ["bin", "bin", "if"]
        # A function can only call one declared before it, so the first body
        # has nothing to call and the choice is absent there.
        if funcs:
            choices += ["call", "call"]
    kind = rng.choice(choices)
    if kind == "lit":
        return ("lit", rng.choice(LITS))
    if kind == "var":
        return ("var", rng.choice(vars))
    if kind == "bin":
        return ("bin", rng.choice(BIN), gen(rng, depth - 1, vars, funcs),
                gen(rng, depth - 1, vars, funcs))
    if kind == "if":
        return ("if", gen_cond(rng, depth - 1, vars, funcs),
                gen(rng, depth - 1, vars, funcs), gen(rng, depth - 1, vars, funcs))
    return ("call", rng.randrange(len(funcs)), gen(rng, depth - 1, vars, funcs),
            gen(rng, depth - 1, vars, funcs))


def gen_cond(rng, depth, vars, funcs):
    return ("bin", rng.choice(CMP), gen(rng, depth - 1, vars, funcs),
            gen(rng, depth - 1, vars, funcs))


def gen_program(rng, n_lets=6, n_funcs=2):
    funcs = []
    for _ in range(n_funcs):
        params = ["p0", "p1"]
        body = gen(rng, rng.randint(1, 3), [0, 1], funcs)
        funcs.append((params, body))
    lets = []
    for i in range(n_lets):
        lets.append(("v%d" % i, gen(rng, rng.randint(1, 3), list(range(i)), funcs)))
    return funcs, lets, gen(rng, rng.randint(1, 3), list(range(n_lets)), funcs)


# ------------------------------------------------------------------ rendering

def render(node, names):
    kind = node[0]
    if kind == "lit":
        return str(node[1])
    if kind == "var":
        return names[node[1]]
    if kind == "if":
        return "(if (%s) { %s } else { %s })" % (
            render(node[1], names), render(node[2], names), render(node[3], names))
    if kind == "call":
        return "f%d(%s, %s)" % (node[1], render(node[2], names), render(node[3], names))
    return "(%s %s %s)" % (render(node[2], names), node[1], render(node[3], names))


def source_of(funcs, lets, final):
    out = ['use "%s";' % PRELUDE]
    for k, (params, body) in enumerate(funcs):
        out.append("fn f%d(%s): int {" % (k, ", ".join("%s: int" % p for p in params)))
        out.append("    return %s;" % render(body, {i: p for i, p in enumerate(params)}))
        out.append("}")
    out.append("fn compute(): int {")
    names = {i: n for i, (n, _) in enumerate(lets)}
    for name, tree in lets:
        out.append("    let %s = %s;" % (name, render(tree, names)))
    out.append("    return %s;" % render(final, names))
    out.append("}")
    out.append('fn main(): unit { show("r", compute()); }')
    out.append("main();")
    return "\n".join(out) + "\n"


# ----------------------------------------------------------------- evaluation

def evaluate(node, env, funcs):
    """The Python answer, or TRAP for a program that must stop."""
    kind = node[0]
    if kind == "lit":
        return node[1]
    if kind == "var":
        v = env[node[1]]
        return TRAP if v == TRAP else v
    if kind == "if":
        c = evaluate(node[1], env, funcs)
        if c == TRAP:
            return TRAP
        return evaluate(node[2] if c else node[3], env, funcs)
    if kind == "call":
        a = evaluate(node[2], env, funcs)
        b = evaluate(node[3], env, funcs)
        if a == TRAP or b == TRAP:
            return TRAP
        _, body = funcs[node[1]]
        return evaluate(body, [a, b], funcs)
    a = evaluate(node[2], env, funcs)
    b = evaluate(node[3], env, funcs)
    if a == TRAP or b == TRAP:
        return TRAP
    op = node[1]
    if op == "+":
        r = a + b
    elif op == "-":
        r = a - b
    elif op == "*":
        r = a * b
    elif op == "/":
        if b == 0:
            return TRAP
        r = div_trunc(a, b)
    elif op == "%":
        if b == 0:
            return TRAP
        r = a - div_trunc(a, b) * b
    else:
        return 1 if {"<": a < b, "<=": a <= b, ">": a > b, ">=": a >= b,
                     "==": a == b, "!=": a != b}[op] else 0
    return TRAP if r < I64_MIN or r > I64_MAX else r


def run(src, workdir, tag):
    path = os.path.join(workdir, tag + ".fl")
    with open(path, "w") as fh:
        fh.write(src)
    env = dict(os.environ, FLINT_ROOT=REPO)
    build = subprocess.run([DRIVER, path, "-o", os.path.join(workdir, tag)],
                           capture_output=True, text=True, env=env, timeout=180)
    if build.returncode != 0:
        return ("refused", build.stderr.strip()[:200])
    run = subprocess.run([os.path.join(workdir, tag)], capture_output=True,
                         text=True, timeout=60, stdin=subprocess.DEVNULL)
    if run.returncode == 134:
        return ("trap", (run.stdout + run.stderr).strip()[:80])
    if run.returncode != 0:
        return ("crash", "exit %d %s" % (run.returncode, run.stderr.strip()[:80]))
    return ("ok", run.stdout.strip())


def main():
    seed0 = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 200
    failures = []
    traps = 0
    with tempfile.TemporaryDirectory() as workdir:
        for n in range(count):
            rng = random.Random(seed0 + n)
            funcs, lets, final = gen_program(rng)
            src = source_of(funcs, lets, final)
            env = []
            stopped = False
            for _, tree in lets:
                v = evaluate(tree, env, funcs)
                env.append(v)
                if v == TRAP:
                    stopped = True
            want = TRAP if stopped else evaluate(final, env, funcs)
            got = run(src, workdir, "f%d" % n)
            if want == TRAP:
                if got[0] == "trap":
                    traps += 1
                else:
                    failures.append((seed0 + n, "expected a trap, got %s %s" % got, src))
            elif got[0] != "ok":
                failures.append((seed0 + n, "expected %s, got %s %s" % (want, got[0], got[1]), src))
            elif got[1] != "r=%s" % want:
                failures.append((seed0 + n, "expected %s, got %s" % (want, got[1]), src))
    print("programs=%d traps_expected_and_seen=%d failures=%d" % (count, traps, len(failures)))
    for seed, why, src in failures[:4]:
        print("\n=== seed %d: %s" % (seed, why))
        print(src)
    return 1 if failures else 0


sys.exit(main())