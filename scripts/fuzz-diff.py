#!/usr/bin/env python3
"""A differential fuzzer over the whole language, not over expressions alone.

The first fuzzer generated expression trees and called leaf functions. It
found nothing in the compiler, because the paths this session's defects lived
in were the ones it never generated: loops, records, arrays, strings, `match`,
and the order in which things are evaluated.

This one generates a program of statements and reads the bytes it prints. The
same program is interpreted here, with the language's own rules, and the two
answers are compared byte for byte. Where the program traps, the expected
answer is the trap: the message the runtime prints and the status 134.

A trap in any statement stops the program, whether or not a later statement
reads what the trapped statement was computing, because every statement runs.

The generator also prints from inside expressions, so the order of evaluation
is part of the answer: a call's arguments, a record's fields, and a loop's two
bounds are all read where they are written.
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

class Trap:
    """A trap, with the message the runtime prints for it."""

    def __init__(self, message):
        self.message = message


def is_trap(value):
    return isinstance(value, Trap)

DIV_ZERO = "flint: division by zero"
OVERFLOW = "flint: integer overflow"
OUT_OF_RANGE = "flint: index out of range"
ASSERT_FAILED = "flint: assertion failed: "

INT = "int"
BOOL = "bool"
STR = "string"
ARR = "arr"
REC = "rec"
OPT = "opt"

SMALL = [0, 1, 2, 3, 7, 10, 100, -1, -5, 1000, 65536]
EDGES = [I64_MIN, I64_MIN + 1, -1, 0, 1, I64_MAX - 1, I64_MAX, 2 ** 31, -(2 ** 31), -(2 ** 31) - 1]
WORDS = ["alpha", "beta", "", "a", "zz", "Ana"]


def trunc_div(a, b):
    q = abs(a) // abs(b)
    return -q if (a < 0) != (b < 0) else q


def in_range(value):
    return I64_MIN <= value <= I64_MAX


# ---------------------------------------------------------------- generation


def gen(rng, ty, depth, scope):
    """A tree of the given type. The scope is the list of names in scope."""
    if ty == INT:
        return gen_int(rng, depth, scope)
    if ty == BOOL:
        return gen_bool(rng, depth, scope)
    if ty == STR:
        return gen_str(rng, depth, scope)
    if ty == ARR:
        return gen_arr(rng, depth, scope)
    if ty == REC:
        return gen_rec(rng, depth, scope)
    return gen_opt(rng, depth, scope)


def names_of(rng, scope, ty):
    return [name for name, kind, _ in scope if kind == ty]


def length_of(scope, name):
    """The length of an array that is in scope."""
    for entry in scope:
        if entry[0] == name:
            return entry[2]
    return 0


def gen_int(rng, depth, scope):
    choices = ["lit"]
    ints = names_of(rng, scope, INT)
    if ints:
        choices += ["var", "var"]
    if depth > 0:
        choices += ["bin", "bin", "if", "call", "call", "wcall"]
        arrs = names_of(rng, scope, ARR)
        recs = names_of(rng, scope, REC)
        opts = names_of(rng, scope, OPT)
        if arrs:
            choices += ["index", "len"]
        if recs:
            choices += ["field"]
        if opts:
            choices += ["match"]
    kind = rng.choice(choices)
    if kind == "lit":
        if rng.random() < 0.2:
            return ("lit", rng.choice(EDGES))
        return ("lit", rng.choice(SMALL))
    if kind == "var":
        return ("var", ints[rng.randrange(len(ints))])
    if kind == "bin":
        op = rng.choice(["+", "-", "*", "/", "%"])
        return ("bin", op,
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "if":
        return ("if", gen_bool(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "call":
        which = rng.randrange(2)
        return ("call", which,
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "wcall":
        return ("wcall", gen_int(rng, depth - 1, scope))
    if kind == "index":
        arrs = names_of(rng, scope, ARR)
        chosen = arrs[rng.randrange(len(arrs))]
        # The boundary that matters is the one past the end, and a random tree
        # almost never lands on it: an array of three read at three is refused
        # by the check and read past the end by a check that is one comparison
        # short. Half the reads aim there on purpose.
        if rng.random() < 0.6:
            at = ("lit", length_of(scope, chosen))
        else:
            at = ("lit", rng.randrange(5))
        return ("index", ("var", chosen), at)
    if kind == "len":
        arrs = names_of(rng, scope, ARR)
        return ("len", ("var", arrs[rng.randrange(len(arrs))]))
    if kind == "field":
        recs = names_of(rng, scope, REC)
        return ("field", ("var", recs[rng.randrange(len(recs))]),
                rng.randrange(2))
    opts = names_of(rng, scope, OPT)
    return ("match", ("var", opts[rng.randrange(len(opts))]),
            gen_int(rng, depth - 1, scope),
            gen_int(rng, depth - 1, scope))


def gen_bool(rng, depth, scope):
    choices = ["cmp"]
    bools = names_of(rng, scope, BOOL)
    if bools:
        choices += ["var", "var"]
    if depth > 0:
        choices += ["not", "if", "eq"]
    kind = rng.choice(choices)
    if kind == "cmp":
        return ("bin", rng.choice(["<", "<=", ">", ">="]),
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "eq":
        return ("bin", rng.choice(["==", "!="]),
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "var":
        return ("var", bools[rng.randrange(len(bools))])
    if kind == "not":
        return ("not", gen_bool(rng, depth - 1, scope))
    return ("if", gen_bool(rng, depth - 1, scope),
            gen_bool(rng, depth - 1, scope),
            gen_bool(rng, depth - 1, scope))


def gen_str(rng, depth, scope):
    choices = ["lit"]
    strs = names_of(rng, scope, STR)
    if strs:
        choices += ["var", "var"]
    if depth > 0:
        choices += ["cat"]
    kind = rng.choice(choices)
    if kind == "lit":
        return ("strlit", rng.choice(WORDS))
    if kind == "var":
        return ("var", strs[rng.randrange(len(strs))])
    return ("cat", gen_str(rng, depth - 1, scope), gen_str(rng, depth - 1, scope))


def gen_arr(rng, depth, scope):
    count = rng.randrange(4)
    return ("arr", [gen_int(rng, max(0, depth - 1), scope) for _ in range(count)])


def gen_rec(rng, depth, scope):
    return ("rec", gen_int(rng, depth - 1, scope), gen_int(rng, depth - 1, scope))


def gen_opt(rng, depth, scope):
    if rng.random() < 0.5:
        return ("some", gen_int(rng, depth - 1, scope))
    return ("none",)


# ---------------------------------------------------------------- statements


def gen_statements(rng, count, scope, depth, counter):
    """A list of statements and the scope they leave behind.

    The counter names every binding the program makes, so a name is never
    bound twice: a shadowed name would make the program mean something other
    than the scope the generator wrote down.
    """
    statements = []
    local = list(scope)
    for _ in range(count):
        kind = rng.choice(["let", "let", "show", "showb", "say", "for", "assert",
                           "let", "show"])
        name = "v%d" % counter[0]
        counter[0] += 1
        if kind == "let":
            ty = rng.choice([INT, INT, INT, STR, ARR, REC, OPT])
            if ty == OPT:
                node = gen_opt(rng, depth, local)
                statements.append(("letopt", name, node))
                local.append((name, OPT, 0))
            elif ty == ARR:
                node = gen_arr(rng, depth, local)
                statements.append(("letarr", name, node))
                local.append((name, ARR, len(node[1])))
            elif ty == REC:
                node = gen_rec(rng, depth, local)
                statements.append(("letrec", name, node))
                local.append((name, REC, 0))
            elif ty == STR:
                node = gen_str(rng, depth, local)
                statements.append(("letstr", name, node))
                local.append((name, STR, 0))
            else:
                node = gen_int(rng, depth, local)
                statements.append(("let", name, node))
                local.append((name, INT, 0))
        elif kind == "show":
            statements.append(("show", "t%d" % counter[0], gen_int(rng, depth, local)))
            counter[0] += 1
        elif kind == "showb":
            statements.append(("showb", "t%d" % counter[0], gen_bool(rng, depth, local)))
            counter[0] += 1
        elif kind == "say":
            statements.append(("say", gen_str(rng, depth, local)))
        elif kind == "assert":
            statements.append(("assert", gen_bool(rng, depth, local),
                               "a%d" % counter[0]))
            counter[0] += 1
        else:
            # A counted loop. The bounds are read once each, where they are
            # written, so the lower bound's prints come first.
            # The bounds are small, because a loop over ten billion passes is
            # a program that never finishes. They are still expressions, and
            # sometimes they are calls, so the order the two are read in is
            # part of the answer.
            low = ("lit", rng.randrange(4))
            high = ("lit", rng.randrange(5))
            if rng.random() < 0.5:
                low = ("call", 0, ("lit", rng.randrange(4)),
                       ("lit", rng.randrange(4)))
            if rng.random() < 0.5:
                # The upper bound prints as well, so the order the two bounds
                # are read in is part of the answer.
                high = ("call", 2, ("lit", rng.randrange(7)),
                        ("lit", rng.randrange(7)))
            counter_name = "i%d" % counter[0]
            counter[0] += 1
            inner_scope = list(local) + [(counter_name, INT, 0)]
            body, body_scope = gen_statements(rng, rng.randrange(3),
                                              inner_scope, max(0, depth - 1),
                                              counter)
            statements.append(("for", counter_name, low, high, body,
                               body_scope))
    return statements, local


# ----------------------------------------------------------------- rendering


def render(node, scope):
    kind = node[0]
    if kind == "lit":
        # The smallest integer has no literal of its own: the lexer reads the
        # digits as a number that does not fit, so it is written as an
        # expression that arrives there.
        if node[1] == I64_MIN:
            return "(0 - 9223372036854775807 - 1)"
        return str(node[1])
    if kind == "strlit":
        return '"%s"' % node[1]
    if kind == "var":
        return scope[node[1]]
    if kind == "matchvar":
        return "w"
    if kind == "bin":
        return "(%s %s %s)" % (render(node[2], scope), node[1],
                               render(node[3], scope))
    if kind == "neg":
        return "(0 - %s)" % render(node[1], scope)
    if kind == "not":
        return "(!%s)" % render(node[1], scope)
    if kind == "if":
        return "(if (%s) { %s } else { %s })" % (
            render(node[1], scope), render(node[2], scope), render(node[3], scope))
    if kind == "call":
        return "h%d(%s, %s)" % (node[1], render(node[2], scope),
                                render(node[3], scope))
    if kind == "wcall":
        return "w0(%s)" % render(node[1], scope)
    if kind == "index":
        return "(%s)[%s]" % (render(node[1], scope), render(node[2], scope))
    if kind == "field":
        return "%s.%s" % (render(node[1], scope), "ab"[node[2]])
    if kind == "len":
        return "flint_rt_block_len(%s)" % render(node[1], scope)
    if kind == "strlen":
        return "flint_rt_str_len(%s)" % render(node[2], scope)
    if kind == "match":
        return "match %s { None => %s, Some(w) => %s }" % (
            render(node[1], scope), render(node[2], scope), render(node[3], scope))
    if kind == "some":
        return "Some(%s)" % render(node[1], scope)
    if kind == "none":
        return "None"
    if kind == "cat":
        return "(%s + %s)" % (render(node[1], scope), render(node[2], scope))
    if kind == "arr":
        return "[%s]" % ", ".join(render(e, scope) for e in node[1])
    if kind == "rec":
        return "{ a: %s, b: %s }" % (render(node[1], scope), render(node[2], scope))
    raise AssertionError("unknown node %r" % (kind,))


def render_statements(statements, scope, indent):
    lines = []
    pad = " " * indent
    for statement in statements:
        kind = statement[0]
        if kind == "let":
            lines.append("%slet %s = %s;" % (pad, statement[1],
                                             render(statement[2], scope)))
        elif kind == "letstr":
            lines.append("%slet %s = %s;" % (pad, statement[1],
                                             render(statement[2], scope)))
        elif kind == "letopt":
            lines.append("%slet %s: Option(int) = %s;" % (pad, statement[1],
                                                          render(statement[2], scope)))
        elif kind == "letarr":
            lines.append("%slet %s: [int] = %s;" % (pad, statement[1],
                                                    render(statement[2], scope)))
        elif kind == "letrec":
            lines.append("%slet %s: R = %s;" % (pad, statement[1],
                                                render(statement[2], scope)))
        elif kind == "show":
            lines.append('%sshow("%s", %s);' % (pad, statement[1],
                                                render(statement[2], scope)))
        elif kind == "showb":
            lines.append('%sshow_b("%s", %s);' % (pad, statement[1],
                                                  render(statement[2], scope)))
        elif kind == "say":
            lines.append("%ssay(%s);" % (pad, render(statement[1], scope)))
        elif kind == "assert":
            lines.append('%sassert %s, "%s";' % (pad, render(statement[1], scope),
                                                 statement[2]))
        elif kind == "for":
            inner = {name: name for name, _, _ in statement[5]}
            body = render_statements(statement[4], inner, indent + 4)
            lines.append("%sfor %s in %s..%s {" % (
                pad, statement[1], render(statement[2], scope),
                render(statement[3], scope)))
            lines.extend(body)
            lines.append("%s}" % pad)
    return lines


def source_of(statements, scope):
    out = ['use "%s";' % PRELUDE]
    out.append("type R = { a: int, b: int };")
    out.append("fn h0(x: int, y: int): int {")
    out.append("    show(\"h0\", x + y);")
    out.append("    return x + y;")
    out.append("}")
    out.append("fn h1(x: int, y: int): int {")
    out.append("    return x - y;")
    out.append("}")
    out.append("fn h2(x: int, y: int): int {")
    out.append("    show(\"h2\", x - y);")
    out.append("    return x - y;")
    out.append("}")
    out.append("fn w0(n: int): int {")
    out.append("    while (n > 0) {")
    out.append("        show(\"w\", n);")
    out.append("        return n;")
    out.append("    };")
    out.append("    return 0 - 1;")
    out.append("}")
    out.append("fn main(): unit {")
    out.extend(render_statements(statements, scope, 4))
    out.append("}")
    out.append("main();")
    return "\n".join(out) + "\n"


# --------------------------------------------------------------- evaluation


def ev(node, env, out):
    """The value of a node, or a trap. The trap carries its message."""
    kind = node[0]
    if kind == "lit":
        return node[1]
    if kind == "strlit":
        return node[1]
    if kind == "var":
        return env[node[1]]
    if kind == "matchvar":
        return env["w"]
    if kind == "bin":
        op = node[1]
        a = ev(node[2], env, out)
        if is_trap(a):
            return a
        b = ev(node[3], env, out)
        if is_trap(b):
            return b
        if op == "==":
            return 1 if a == b else 0
        if op == "!=":
            return 1 if a != b else 0
        if op == "<":
            return 1 if a < b else 0
        if op == "<=":
            return 1 if a <= b else 0
        if op == ">":
            return 1 if a > b else 0
        if op == ">=":
            return 1 if a >= b else 0
        if op == "+":
            r = a + b
        elif op == "-":
            r = a - b
        elif op == "*":
            r = a * b
        elif op == "/":
            if b == 0:
                return Trap(DIV_ZERO)
            if a == I64_MIN and b == -1:
                return Trap(OVERFLOW)
            r = trunc_div(a, b)
        else:
            if b == 0:
                return Trap(DIV_ZERO)
            if a == I64_MIN and b == -1:
                return Trap(OVERFLOW)
            r = a - trunc_div(a, b) * b
        if not in_range(r):
            return Trap(OVERFLOW)
        return r
    if kind == "neg":
        a = ev(node[1], env, out)
        if is_trap(a):
            return a
        if not in_range(-a):
            return Trap(OVERFLOW)
        return -a
    if kind == "not":
        a = ev(node[1], env, out)
        if is_trap(a):
            return a
        return 0 if a else 1
    if kind == "if":
        c = ev(node[1], env, out)
        if is_trap(c):
            return c
        return ev(node[2] if c else node[3], env, out)
    if kind == "call":
        a = ev(node[2], env, out)
        if is_trap(a):
            return a
        b = ev(node[3], env, out)
        if is_trap(b):
            return b
        if node[1] == 0:
            total = a + b
            if not in_range(total):
                return Trap(OVERFLOW)
            out.append("h0=%d" % total)
            return total
        total = a - b
        if not in_range(total):
            return Trap(OVERFLOW)
        if node[1] == 2:
            out.append("h2=%d" % total)
        return total
    if kind == "wcall":
        n = ev(node[1], env, out)
        if is_trap(n):
            return n
        if n > 0:
            out.append("w=%d" % n)
            return n
        return -1
    if kind == "index":
        arr = ev(node[1], env, out)
        at = ev(node[2], env, out)
        if is_trap(arr):
            return arr
        if is_trap(at):
            return at
        if at < 0 or at >= len(arr):
            return Trap(OUT_OF_RANGE)
        return arr[at]
    if kind == "field":
        rec = ev(node[1], env, out)
        if is_trap(rec):
            return rec
        return rec[node[2]]
    if kind == "len":
        arr = ev(node[1], env, out)
        if is_trap(arr):
            return arr
        return len(arr)
    if kind == "match":
        subject = ev(node[1], env, out)
        if is_trap(subject):
            return subject
        if subject is None:
            return ev(node[2], env, out)
        inner = dict(env)
        inner["w"] = subject
        return ev(node[3], inner, out)
    if kind == "some":
        a = ev(node[1], env, out)
        if is_trap(a):
            return a
        return a
    if kind == "none":
        return None
    if kind == "cat":
        a = ev(node[1], env, out)
        if is_trap(a):
            return a
        b = ev(node[2], env, out)
        if is_trap(b):
            return b
        return a + b
    if kind == "arr":
        values = []
        for element in node[1]:
            value = ev(element, env, out)
            if is_trap(value):
                return value
            values.append(value)
        return values
    if kind == "rec":
        a = ev(node[1], env, out)
        if is_trap(a):
            return a
        b = ev(node[2], env, out)
        if is_trap(b):
            return b
        return (a, b)
    raise AssertionError("unknown node %r" % (kind,))


def run_statements(statements, env, out):
    """Runs statements until one of them traps. The trap is returned."""
    for statement in statements:
        kind = statement[0]
        if kind in ("let", "letstr"):
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            env[statement[1]] = value
        elif kind == "letopt":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            env[statement[1]] = value
        elif kind == "letarr":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            env[statement[1]] = value
        elif kind == "letrec":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            env[statement[1]] = value
        elif kind == "show":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            out.append("%s=%d" % (statement[1], value))
        elif kind == "showb":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            out.append("%s=%d" % (statement[1], value))
        elif kind == "say":
            value = ev(statement[1], env, out)
            if is_trap(value):
                return value
            out.append(value)
        elif kind == "assert":
            value = ev(statement[1], env, out)
            if is_trap(value):
                return value
            if not value:
                return Trap(ASSERT_FAILED + statement[2])
        elif kind == "for":
            low = ev(statement[2], env, out)
            if is_trap(low):
                return low
            high = ev(statement[3], env, out)
            if is_trap(high):
                return high
            counter = low
            while counter < high:
                inner = dict(env)
                inner[statement[1]] = counter
                trap = run_statements(statement[4], inner, out)
                if trap is not None:
                    return trap
                counter += 1
    return None


def expected(statements, scope):
    """The bytes the program must print, and the status it must exit with."""
    env = {}
    out = []
    trap = run_statements(statements, env, out)
    text = "".join(line + "\n" for line in out)
    if trap is None:
        return text, 0
    return text + trap.message + "\n", 134


# --------------------------------------------------------------------- run


def run_source(src, workdir, tag):
    path = os.path.join(workdir, tag + ".fl")
    with open(path, "w") as fh:
        fh.write(src)
    env = dict(os.environ, FLINT_ROOT=REPO)
    build = subprocess.run([DRIVER, path, "-o", os.path.join(workdir, tag)],
                           capture_output=True, text=True, env=env, timeout=180)
    if build.returncode != 0:
        return ("refused", build.stdout + build.stderr, 1)
    run = subprocess.run([os.path.join(workdir, tag)], capture_output=True,
                         text=True, timeout=60, stdin=subprocess.DEVNULL)
    return ("ran", run.stdout, run.returncode)


def main():
    seed0 = int(sys.argv[1]) if len(sys.argv) > 1 else 0
    count = int(sys.argv[2]) if len(sys.argv) > 2 else 100
    failures = []
    traps = 0
    with tempfile.TemporaryDirectory() as workdir:
        for n in range(count):
            rng = random.Random(seed0 + n)
            statements, scope = gen_statements(rng, rng.randrange(3, 8), [], 3,
                                               [0])
            names = {name: name for name, _, _ in scope}
            src = source_of(statements, names)
            want_text, want_status = expected(statements, names)
            got = run_source(src, workdir, "s%d" % n)
            if got[0] == "refused":
                failures.append((seed0 + n, "the compiler refused it: %s" % got[1][:200], src))
                continue
            if got[1] != want_text or got[2] != want_status:
                failures.append((seed0 + n,
                                 "wanted status %d and %r, got status %d and %r"
                                 % (want_status, want_text, got[2], got[1]), src))
            elif want_status == 134:
                traps += 1
    print("programs=%d traps_expected_and_seen=%d failures=%d"
          % (count, traps, len(failures)))
    for seed, why, src in failures[:3]:
        print("\n=== seed %d: %s" % (seed, why))
        print(src)
    return 1 if failures else 0


sys.exit(main())
