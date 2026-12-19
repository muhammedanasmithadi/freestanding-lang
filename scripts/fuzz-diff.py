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

Every program also carries the language features whose edges are easy to miss:
a terminating `while`, finite floats and float traps, a bounded recursive user
function, a `let Some` on both paths, a record spread, a descending `for`, an
accumulator built through a small recursion and frozen into an ordinary block,
a block of strings joined into one with two pieces past 256 bytes — the length
the old join read as a byte — and the second hand-off of one accumulator down two paths, which is the one
read the checker accepts and the runtime has to stop. The Python side models
each one from the language's rules rather than from the compiler's output.
"""
import math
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

class Out(list):
    """A list of output lines that tracks whether the cursor is at line start.

    flint_rt_put_i64 writes digits with no newline, so consecutive puti calls
    concatenate on the same line. Other output (show, say, etc.) ends with a
    newline and starts a new line.
    """

    def __init__(self):
        super().__init__()
        self.line_complete = True

    def append(self, text, complete=True):
        if self.line_complete:
            super().append(text)
        else:
            self[-1] += text
        self.line_complete = complete


class Trap:
    """A trap, with the message the runtime prints for it."""

    def __init__(self, message, origin=None):
        self.message = message
        # The origin separates traps with the same text. An integer division
        # and a float division both say "division by zero", but only the float
        # path came from the float feature.
        self.origin = origin


def is_trap(value):
    return isinstance(value, Trap)

DIV_ZERO = "flint: division by zero"
OVERFLOW = "flint: integer overflow"
OUT_OF_RANGE = "flint: index out of range"
ASSERT_FAILED = "flint: assertion failed: "
FLOAT_SUM_TRAP = "flint: a float sum left the finite numbers"
FLOAT_DIFF_TRAP = "flint: a float difference left the finite numbers"
FLOAT_PRODUCT_TRAP = "flint: a float product left the finite numbers"
FLOAT_QUOTIENT_TRAP = "flint: a float quotient left the finite numbers"
FLOAT_COMPARE_TRAP = "flint: comparing a float that does not exist"
TRANSIENT_TRAP = "flint: the accumulator was already handed on"
FLOAT_TRAP_LABELS = [
    (DIV_ZERO, "division_by_zero"),
    (FLOAT_SUM_TRAP, "sum"),
    (FLOAT_DIFF_TRAP, "difference"),
    (FLOAT_PRODUCT_TRAP, "product"),
    (FLOAT_QUOTIENT_TRAP, "quotient"),
    (FLOAT_COMPARE_TRAP, "comparison"),
]

INT = "int"
FLOAT = "float"
BOOL = "bool"
STR = "string"
ARR = "arr"
REC = "rec"
OPT = "opt"

SMALL = [0, 1, 2, 3, 7, 10, 100, -1, -5, 1000, 65536]
EDGES = [I64_MIN, I64_MIN + 1, -1, 0, 1, I64_MAX - 1, I64_MAX, 2 ** 31, -(2 ** 31), -(2 ** 31) - 1]
WORDS = ["alpha", "beta", "", "a", "zz", "Ana"]
# Strings past 256 bytes. The length of a Flint string is a word, but the
# join that builds one from a block of pieces once read each piece's length
# as a byte, so a 320-byte piece joined to a 320-byte piece produced a
# 641-byte answer inside a 129-byte block. Nothing below 256 can reach that
# path, so a quarter of the literals are big enough to force a multi-byte
# length through every string operation the generator can reach.
BIG_WORDS = ["a" * 257, "b" * 300, "Ana" * 120, "zz" * 200]
FLOAT_LITS = ["0.25", "0.5", "1.0", "1.5", "2.25", "3.75", "10.0", "-0.5", "-1.25"]
# The sizes an accumulator is built with. The first capacity is four words, so
# these are the empty accumulator, the one that fits it exactly, the one that
# makes the next push widen, and two further doublings. A build is a recursion
# and one frame is a few dozen bytes, so the sizes stay small on purpose: the
# wall an accumulator opens is gated by scripts/arena-check.py, and the bytes a
# build costs are gated by the runtime's own tests.
ACCUMULATOR_SIZES = [0, 1, 2, 4, 5, 9, 17, 33]


def trunc_div(a, b):
    q = abs(a) // abs(b)
    return -q if (a < 0) != (b < 0) else q


def in_range(value):
    return I64_MIN <= value <= I64_MAX


def float_text(value):
    """The six-place text the runtime prints for a finite float."""
    negative = value < 0.0
    magnitude = -value if negative else value
    # The runtime multiplies by one million, adds one half, and truncates to
    # an unsigned integer. Python's int truncates a positive value the same
    # way, so the two answers agree digit for digit.
    digits = int(magnitude * 1_000_000.0 + 0.5)
    whole, fraction = divmod(digits, 1_000_000)
    sign = "-" if negative else ""
    return "%s%d.%06d" % (sign, whole, fraction)


# ------------------------------------------------------- the one-owner accumulator

# The three states one cell can be in. A push answers a new cell and leaves the
# one it was given spent, a freeze shares the elements with an ordinary block,
# and a read of a cell that was already handed on is the trap the runtime
# answers with. The model holds the same rule, so a program that slips a second
# name past the checker is read the same way here as it is run there.
LIVE = "live"
SPENT = "spent"
FROZEN = "frozen"


class Accumulator:
    """One accumulator under construction, and the one-owner rule it answers to.

    A push answers a new cell holding one more element and spends the cell it
    was given, which is what stops a second hand-off from writing into another
    owner's elements. A freeze answers an ordinary block sharing the elements,
    because the cell it consumed is spent and nothing can write them again.
    """

    def __init__(self):
        self.elements = []
        self.state = LIVE

    def push(self, value):
        if self.state != LIVE:
            return Trap(TRANSIENT_TRAP, "accumulator")
        grown = Accumulator()
        grown.elements = self.elements + [value]
        self.state = SPENT
        return grown

    def freeze(self):
        if self.state != LIVE:
            return Trap(TRANSIENT_TRAP, "accumulator")
        self.state = FROZEN
        return list(self.elements)


def acc_build(count):
    """The block the build freezes, walked the way the program walks it.

    The recursion hands every cell on exactly once, so no cell is read twice
    and a build that respects the rule reaches its freeze. The sizes a program
    is generated with cross the first capacity doublings and include the empty
    accumulator, so every length a build can answer is one a read can aim at.
    """
    cell = Accumulator()
    index = 0
    while index < count:
        grown = cell.push(index)
        if is_trap(grown):
            return grown
        cell = grown
        index += 1
    return cell.freeze()


# ---------------------------------------------------------------- generation


def gen(rng, ty, depth, scope):
    """A tree of the given type. The scope is the list of names in scope."""
    if ty == INT:
        return gen_int(rng, depth, scope)
    if ty == FLOAT:
        return gen_float(rng, depth, scope)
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


def fields_of(scope, name):
    """The field names of a record that is in scope."""
    for entry in scope:
        if entry[0] == name:
            return entry[2]
    return ()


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
        strs = names_of(rng, scope, STR)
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
        chosen = recs[rng.randrange(len(recs))]
        fields = fields_of(scope, chosen)
        return ("field", ("var", chosen), fields[rng.randrange(len(fields))])
    opts = names_of(rng, scope, OPT)
    if kind == "match":
        return ("match", ("var", opts[rng.randrange(len(opts))]),
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    raise AssertionError("unknown int node %r" % (kind,))


def gen_float(rng, depth, scope):
    choices = ["lit"]
    floats = names_of(rng, scope, FLOAT)
    if floats:
        choices += ["var", "var"]
    if depth > 0:
        choices += ["bin", "bin"]
    kind = rng.choice(choices)
    if kind == "lit":
        return ("fltlit", rng.choice(FLOAT_LITS))
    if kind == "var":
        return ("var", floats[rng.randrange(len(floats))])
    # The operands of the arithmetic may themselves be arithmetic, so the
    # generator reaches an expression whose type is known only by working it
    # out. The emitter once read such an expression as an int, which made it
    # compare the bits of two floats.
    return ("fbin", rng.choice(["+", "-", "*", "/"]),
            gen_float(rng, depth - 1, scope),
            gen_float(rng, depth - 1, scope))


def gen_bool(rng, depth, scope):
    choices = ["cmp"]
    bools = names_of(rng, scope, BOOL)
    floats = names_of(rng, scope, FLOAT)
    if bools:
        choices += ["var", "var"]
    if floats:
        choices += ["fcmp", "fcmp"]
    if depth > 0:
        choices += ["not", "if", "eq"]
    kind = rng.choice(choices)
    if kind == "cmp":
        return ("bin", rng.choice(["<", "<=", ">", ">="]),
                gen_int(rng, depth - 1, scope),
                gen_int(rng, depth - 1, scope))
    if kind == "fcmp":
        # The operands may be arithmetic, so the comparison reads two numbers
        # and not two bits.
        return ("fbin", rng.choice(["<", "<=", ">", ">=", "==", "!="]),
                gen_float(rng, depth - 1, scope),
                gen_float(rng, depth - 1, scope))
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
        if rng.random() < 0.25:
            return ("strlit", rng.choice(BIG_WORDS))
        return ("strlit", rng.choice(WORDS))
    if kind == "var":
        return ("var", strs[rng.randrange(len(strs))])
    return ("cat", gen_str(rng, depth - 1, scope), gen_str(rng, depth - 1, scope))


def gen_arr(rng, depth, scope):
    count = rng.randrange(4)
    if rng.random() < 0.08:
        # A block past one byte of length, rare enough to keep programs small.
        # The block machinery reads a word here, but nothing else in the
        # corpus covers a length the small blocks cannot carry.
        count = 256 + rng.randrange(64)
    arrs = names_of(rng, scope, ARR)
    if arrs and depth > 0:
        choices = ["lit"]
    else:
        choices = ["lit"]
    kind = rng.choice(choices)
    if kind == "lit":
        return ("arr", [gen_int(rng, max(0, depth - 1), scope) for _ in range(count)])
    raise AssertionError("unknown arr node %r" % (kind,))


def gen_rec(rng, depth, scope):
    return ("rec", [
        ("a", gen_int(rng, depth - 1, scope)),
        ("b", gen_int(rng, depth - 1, scope)),
    ])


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
                           "let", "show", "letfloat", "showf"])
        ints = names_of(rng, scope, INT)
        if ints:
            choices = ["let", "let", "show", "showb", "say", "for", "assert",
                       "let", "show", "letfloat", "showf", "puti"]
        else:
            choices = ["let", "let", "show", "showb", "say", "for", "assert",
                       "let", "show", "letfloat", "showf"]
        kind = rng.choice(choices)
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
                statements.append(("letrec", name, node, "R"))
                local.append((name, REC, ("a", "b")))
            elif ty == STR:
                node = gen_str(rng, depth, local)
                statements.append(("letstr", name, node))
                local.append((name, STR, 0))
            else:
                node = gen_int(rng, depth, local)
                statements.append(("let", name, node))
                local.append((name, INT, 0))
        elif kind == "letfloat":
            node = gen_float(rng, depth, local)
            statements.append(("letfloat", name, node))
            local.append((name, FLOAT, 0))
        elif kind == "show":
            statements.append(("show", "t%d" % counter[0], gen_int(rng, depth, local)))
            counter[0] += 1
        elif kind == "showb":
            statements.append(("showb", "t%d" % counter[0], gen_bool(rng, depth, local)))
            counter[0] += 1
        elif kind == "showf":
            statements.append(("showf", "t%d" % counter[0], gen_float(rng, depth, local)))
            counter[0] += 1
        elif kind == "puti":
            statements.append(("puti", gen_int(rng, depth, local)))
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


def gen_features(rng, counter):
    """The language features every generated program carries.

    The safe part comes first, so a later integer trap cannot hide the
    feature checks. A selected float trap comes last, after the ordinary
    statements, and reaches the runtime only when those statements run.

    The third answer is the list of features this program carries, so the
    summary counts what was generated rather than what was intended.
    """
    statements = []
    scope = []
    features = []

    def binding_name():
        name = "v%d" % counter[0]
        counter[0] += 1
        return name

    def label_name():
        name = "t%d" % counter[0]
        counter[0] += 1
        return name

    # A while condition prints before its body and returns from the body.
    # The return leaves after one pass, so the program terminates even if a
    # compiler reads the condition at the wrong time.
    statements.append(("show", label_name(),
                       ("whilecall", ("lit", 2))))
    statements.append(("show", label_name(),
                       ("whilecall", ("lit", 0))))
    features.append("while")

    # A recursive user function has a small argument, so its calls form a
    # finite tree.
    statements.append(("show", label_name(),
                       ("recurcall", ("lit", rng.randrange(6)))))
    features.append("recursion")

    # A `let Some` reads a present payload and takes the return on the absent
    # path. Both calls are made, so both arms of the feature run.
    statements.append(("show", label_name(),
                       ("somecall", ("some", ("lit", 9)))))
    statements.append(("show", label_name(),
                       ("somecall", ("none",))))
    features.append("let_some")

    # A record spread copies one field, replaces another, and leaves the base
    # alone.
    base_name = binding_name()
    spread_name = binding_name()
    base = ("rec", [
        ("left", ("lit", 4)),
        ("right", ("lit", 9)),
    ])
    spread = ("spreadrec", [
        ("left", ("bin", "+", ("field", ("var", base_name), "left"),
                  ("lit", 5))),
    ], ("var", base_name))
    statements.append(("letrec", base_name, base, "FuzzPair"))
    scope.append((base_name, REC, ("left", "right")))
    statements.append(("letrec", spread_name, spread, "FuzzPair"))
    scope.append((spread_name, REC, ("left", "right")))
    statements.append(("show", label_name(),
                       ("field", ("var", spread_name), "left")))
    statements.append(("show", label_name(),
                       ("field", ("var", spread_name), "right")))
    statements.append(("show", label_name(),
                       ("field", ("var", base_name), "right")))
    features.append("spread")

    # An accumulator is built by a small recursion and frozen into an ordinary
    # block. Every cell is handed on exactly once on the way down, so the build
    # respects the one-owner rule, and the reads that follow name the elements
    # the pushes put in: the length the freeze answered, the first, and the
    # last.
    #
    # The frozen block is deliberately not left in scope for the ordinary
    # statements. Measured, leaving it there takes the float traps the gate
    # saw from 66 to 50 and the programs that reach their own last statement
    # from 117 to 39, because one more small block in scope is one more block
    # the index reads aim past the end of. The block reads the ordinary
    # statements make are the same emitter path either way -- the index check
    # loads the length from the pair and never folds it -- so nothing is lost
    # by reading this one here instead.
    acc_name = binding_name()
    acc_size = rng.choice(ACCUMULATOR_SIZES)
    statements.append(("letarr", acc_name, ("accbuild", acc_size)))
    statements.append(("showacc", label_name(), "len", acc_name))
    if acc_size > 0:
        statements.append(("showacc", label_name(), "at", acc_name, 0))
        statements.append(("showacc", label_name(), "at", acc_name, acc_size - 1))
    features.append("accumulator")

    # A finite float, its printed form, and an ordered comparison.
    float_name = binding_name()
    statements.append(("letfloat", float_name,
                       ("fbin", "+", ("fltlit", "1.5"),
                        ("fltlit", "2.25"))))
    scope.append((float_name, FLOAT, 0))
    statements.append(("showf", label_name(), ("var", float_name)))
    statements.append(("showb", label_name(),
                       ("fbin", "<", ("fltlit", "1.5"),
                        ("fltlit", "2.5"))))
    features.append("floats")

    # A descending range runs zero passes. Its body would print if the bounds
    # were read in the wrong order.
    loop_name = "i%d" % counter[0]
    counter[0] += 1
    loop_label = label_name()
    loop_scope = list(scope) + [(loop_name, INT, 0)]
    statements.append(("for", loop_name, ("lit", 3), ("lit", 0),
                       [("show", loop_label, ("var", loop_name))],
                       loop_scope))
    features.append("descending_for")

    # One of these is generated in a third of the programs. It reaches the
    # runtime when the ordinary statements do not trap first. The trap text
    # is part of the expected answer, including its status 134.
    trap_statements = []
    if rng.random() < 0.35:
        kind = rng.choice(["divzero", "sum", "difference", "product", "quotient"])
        if kind == "divzero":
            node = ("fbin", "/", ("fltlit", "10.0"), ("fltlit", "0.0"))
        elif kind == "sum":
            node = ("fbin", "+", ("fltlit", "1e308"), ("fltlit", "1e308"))
        elif kind == "difference":
            node = ("fbin", "-", ("fltlit", "1e308"), ("fltlit", "-1e308"))
        elif kind == "product":
            node = ("fbin", "*", ("fltlit", "1e300"), ("fltlit", "1e300"))
        else:
            node = ("fbin", "/", ("fltlit", "1e300"), ("fltlit", "1e-300"))
        trap_statements.append(("showf", label_name(), node))

    # The runtime's backstop for the one-owner rule, reached only when the
    # statements before it did not trap first. The checker is deliberately not
    # path sensitive: what one arm of an `if` spends the other did not, and the
    # snapshot comes back after the two arms, so a program that hands the same
    # accumulator on inside one arm and again after them is a program the
    # checker accepts. Two shapes, because the two states a cell can be left in
    # are the two ways to arrive at the second hand-off.
    if rng.random() < 0.5:
        names = [binding_name() for _ in range(4)]
        trap_statements.append(("aliashand", rng.choice(["push", "freeze"]),
                                rng.choice(SMALL), names))

    # A block of strings joined into one, with two pieces past 256 bytes.
    # This is the path a join walks when a piece's length no longer fits in a
    # byte, which is where the length word the join reads crosses its first
    # carry. The ordinary literals never reach it.
    statements.append(("bigjoin", rng.choice(BIG_WORDS), rng.choice(BIG_WORDS)))
    features.append("join")

    # The boundary of the block the freeze answered: one past the last element
    # the pushes put in. The index check reads the length from the pair rather
    # than folding it, so a frozen block is the one block a program reads whose
    # length the emitter could not know. It comes after the second hand-off,
    # because that trap is the one nothing else in the gate catches.
    if rng.random() < 0.5:
        trap_statements.append(("accpast", label_name(), acc_name, acc_size))

    return statements, scope, trap_statements, features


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
    if kind == "fltlit":
        return node[1]
    if kind == "var":
        return scope[node[1]]
    if kind == "matchvar":
        return "w"
    if kind == "bin":
        return "(%s %s %s)" % (render(node[2], scope), node[1],
                               render(node[3], scope))
    if kind == "fbin":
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
    if kind == "whilecall":
        return "while_probe(%s)" % render(node[1], scope)
    if kind == "recurcall":
        return "recur(%s)" % render(node[1], scope)
    if kind == "somecall":
        return "read_some(%s)" % render(node[1], scope)
    if kind == "index":
        return "(%s)[%s]" % (render(node[1], scope), render(node[2], scope))
    if kind == "field":
        return "%s.%s" % (render(node[1], scope), node[2])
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
        fields = ", ".join("%s: %s" % (name, render(value, scope))
                           for name, value in node[1])
        return "{ %s }" % fields
    if kind == "spreadrec":
        fields = ", ".join("%s: %s" % (name, render(value, scope))
                           for name, value in node[1])
        return "{ %s, ..%s }" % (fields, render(node[2], scope))
    if kind == "accbuild":
        # The shape the SPEC and the design examples use: the accumulator
        # travels as a parameter, a push spends it and answers a fuller one,
        # and the bottom of the recursion freezes what it holds.
        return "acc_build(%d, 0, flint_rt_transient_new())" % node[1]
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
        elif kind == "letfloat":
            lines.append("%slet %s: FuzzFloat = %s;" % (pad, statement[1],
                                                         render(statement[2], scope)))
        elif kind == "letrec":
            lines.append("%slet %s: %s = %s;" % (pad, statement[1], statement[3],
                                                 render(statement[2], scope)))
        elif kind == "show":
            lines.append('%sshow("%s", %s);' % (pad, statement[1],
                                                render(statement[2], scope)))
        elif kind == "showb":
            lines.append('%sshow_b("%s", %s);' % (pad, statement[1],
                                                  render(statement[2], scope)))
        elif kind == "showf":
            lines.append('%sshow_f("%s", %s);' % (pad, statement[1],
                                                  render(statement[2], scope)))
        elif kind == "puti":
            lines.append('%sflint_rt_put_i64(%s);' % (pad, render(statement[1], scope)))
        elif kind == "showacc":
            # A read of the block the freeze answered. The length is the number
            # of pushes the build made and not a capacity, so a freeze that
            # answered a wider block than it filled is a disagreement here.
            if statement[2] == "len":
                lines.append('%sshow("%s", flint_rt_block_len(%s));'
                             % (pad, statement[1], statement[3]))
            else:
                lines.append('%sshow("%s", (%s)[%d]);'
                             % (pad, statement[1], statement[3], statement[4]))
        elif kind == "accpast":
            lines.append('%sshow("%s", (%s)[%d]);'
                         % (pad, statement[1], statement[2], statement[3]))
        elif kind == "bigjoin":
            lines.append('%slet bigj0 = "%s";' % (pad, statement[1]))
            lines.append('%slet bigj1 = "%s";' % (pad, statement[2]))
            lines.append('%slet bigjblock: [string] = [bigj0, bigj1, "tail"];' % pad)
            lines.append('%ssay(flint_rt_str_join(bigjblock, ","));' % pad)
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
        elif kind == "aliashand":
            # One accumulator, one `if` whose taken arm hands it on, and a
            # second hand-off after the two arms. The condition is a comparison
            # of two literals rather than a folded true, so the branch is still
            # a branch the emitter has to emit.
            shape, value = statement[1], statement[2]
            cell, arm, frozen, again = statement[3]
            lines.append("%slet %s: transient(int) = flint_rt_transient_new();"
                         % (pad, cell))
            lines.append("%sif (0 <= 1) {" % pad)
            if shape == "push":
                lines.append("%s    let %s: transient(int) = "
                             "flint_rt_transient_push(%s, %d);"
                             % (pad, arm, cell, value))
                lines.append("%s    let %s: [int] = flint_rt_transient_freeze(%s);"
                             % (pad, frozen, arm))
                lines.append('%s    show("alias_len", flint_rt_block_len(%s));'
                             % (pad, frozen))
                lines.append('%s    show("alias_first", (%s)[0]);' % (pad, frozen))
            else:
                lines.append("%s    let %s: [int] = flint_rt_transient_freeze(%s);"
                             % (pad, frozen, cell))
                lines.append('%s    show("alias_len", flint_rt_block_len(%s));'
                             % (pad, frozen))
            lines.append("%s} else {" % pad)
            lines.append('%s    show("alias_len", 0);' % pad)
            lines.append("%s};" % pad)
            lines.append("%slet %s = flint_rt_transient_push(%s, 7);"
                         % (pad, again, cell))
            lines.append('%sshow("alias_after", flint_rt_block_len('
                         "flint_rt_transient_freeze(%s)));" % (pad, again))
    return lines


def source_of(statements, scope):
    out = ['use "%s";' % PRELUDE]
    out.append("type R = { a: int, b: int };")
    out.append("type FuzzInt = int;")
    out.append("type FuzzFloat = float;")
    out.append("type FuzzPair = { left: int, right: int };")
    out.append("type FuzzOption = Option(FuzzInt);")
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
    # The gate helper prints while it reads the condition. The body returns,
    # so a correct loop takes one pass and the order of the two prints is the
    # order the source says it has.
    out.append("fn while_gate(while_gate_n: FuzzInt): bool {")
    out.append("    show(\"while_gate\", while_gate_n);")
    out.append("    return while_gate_n < 3;")
    out.append("}")
    out.append("fn while_probe(while_probe_n: FuzzInt): FuzzInt {")
    out.append("    while (while_gate(while_probe_n)) {")
    out.append("        show(\"while_body\", while_probe_n);")
    out.append("        return while_probe_n;")
    out.append("    };")
    out.append("    return 0 - 1;")
    out.append("}")
    # The argument is small, so the recursive call tree is finite.
    out.append("fn recur(recur_n: FuzzInt): FuzzInt {")
    out.append("    if (recur_n <= 1) {")
    out.append("        return 1;")
    out.append("    };")
    out.append("    return recur_n * recur(recur_n - 1);")
    out.append("}")
    # The accumulator, in the shape the SPEC and the design examples use: it
    # travels as a parameter, a push spends it and answers a fuller one, and
    # the bottom of the recursion freezes what it holds into an ordinary block.
    # The bound is written `n <= i` so the emitter has to compare two values
    # that are both live parameters of the frame it is in.
    out.append("fn acc_build(n: int, i: int, acc: transient(int)): [int] {")
    out.append("    if (n <= i) {")
    out.append("        return flint_rt_transient_freeze(acc);")
    out.append("    };")
    out.append("    return acc_build(n, i + 1, flint_rt_transient_push(acc, i));")
    out.append("}")
    # The payload is bound after the guard. The absent path returns without
    # naming it.
    out.append("fn read_some(read_some_value: FuzzOption): FuzzInt {")
    out.append("    let Some(read_some_payload) = read_some_value else { return 0 - 1; };")
    out.append("    return read_some_payload;")
    out.append("}")
    # The join the bigjoin statement calls. An empty body binds the runtime
    # symbol, exactly as the ports declare it.
    out.append("fn flint_rt_str_join(b: [string], t: string): string {}")
    out.append("fn flint_rt_put_i64(v: int): unit {}")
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
    if kind == "fltlit":
        return float(node[1])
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
    if kind == "fbin":
        op = node[1]
        a = ev(node[2], env, out)
        if is_trap(a):
            return a
        b = ev(node[3], env, out)
        if is_trap(b):
            return b
        if op in ("<", "<=", ">", ">=", "==", "!="):
            if math.isnan(a) or math.isnan(b):
                return Trap(FLOAT_COMPARE_TRAP, "float")
            if op == "<":
                return 1 if a < b else 0
            if op == "<=":
                return 1 if a <= b else 0
            if op == ">":
                return 1 if a > b else 0
            if op == ">=":
                return 1 if a >= b else 0
            if op == "==":
                return 1 if a == b else 0
            return 1 if a != b else 0
        if op == "/" and b == 0.0:
            return Trap(DIV_ZERO, "float")
        if op == "+":
            value = a + b
            reason = FLOAT_SUM_TRAP
        elif op == "-":
            value = a - b
            reason = FLOAT_DIFF_TRAP
        elif op == "*":
            value = a * b
            reason = FLOAT_PRODUCT_TRAP
        else:
            value = a / b
            reason = FLOAT_QUOTIENT_TRAP
        if not math.isfinite(value):
            return Trap(reason, "float")
        # The runtime holds one zero, so an operation that answers a negative
        # zero traps with the same message as an answer outside the finite
        # numbers.
        if value == 0.0 and math.copysign(1.0, value) < 0.0:
            return Trap(reason, "float")
        return value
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
    if kind == "whilecall":
        n = ev(node[1], env, out)
        if is_trap(n):
            return n
        # The condition is read at the top of the pass. The helper prints as
        # it reads the condition, and the body prints before it returns.
        out.append("while_gate=%d" % n)
        if n < 3:
            out.append("while_body=%d" % n)
            return n
        return -1
    if kind == "recurcall":
        n = ev(node[1], env, out)
        if is_trap(n):
            return n
        if n <= 1:
            return 1
        value = n * ev(("recurcall", ("lit", n - 1)), env, out)
        if is_trap(value):
            return value
        if not in_range(value):
            return Trap(OVERFLOW)
        return value
    if kind == "somecall":
        subject = ev(node[1], env, out)
        if is_trap(subject):
            return subject
        if subject is None:
            return -1
        return subject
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
        record = {}
        for name, value_node in node[1]:
            value = ev(value_node, env, out)
            if is_trap(value):
                return value
            record[name] = value
        return record
    if kind == "spreadrec":
        # The base is read first, as the emitter reads it before the literal's
        # own fields. The spread copies that record and the named fields then
        # replace their copies. The base itself is not changed.
        base = ev(node[2], env, out)
        if is_trap(base):
            return base
        record = dict(base)
        for name, value_node in node[1]:
            value = ev(value_node, env, out)
            if is_trap(value):
                return value
            record[name] = value
        return record
    if kind == "accbuild":
        # The recursion the generator writes is a loop in Python, because the
        # elements it freezes are the indices in the order they were pushed and
        # the one-owner rule is respected on every step down.
        return acc_build(node[1])
    raise AssertionError("unknown node %r" % (kind,))


def run_statements(statements, env, out):
    """Runs statements until one of them traps. Returns (trap, None).

    out is an Out instance that tracks line completeness so that flint_rt_put_i64
    (which writes digits with no newline) concatenates consecutive calls on the
    same line, while other output starts a new line.
    """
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
        elif kind == "letfloat":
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
        elif kind == "showf":
            value = ev(statement[2], env, out)
            if is_trap(value):
                return value
            out.append("%s=%s" % (statement[1], float_text(value)))
        elif kind == "puti":
            value = ev(statement[1], env, out)
            if is_trap(value):
                return value
            out.append("%d" % value, complete=False)
        elif kind == "showacc":
            block = env[statement[3]]
            if statement[2] == "len":
                out.append("%s=%d" % (statement[1], len(block)))
                continue
            at = statement[4]
            # One past the end is the boundary the generated boundary read aims
            # at, and it is a trap rather than a zero.
            if at < 0 or at >= len(block):
                return Trap(OUT_OF_RANGE)
            out.append("%s=%d" % (statement[1], block[at]))
        elif kind == "accpast":
            # One past the last element the pushes put in. The block the
            # freeze answered holds exactly that many, so this is the
            # index-out-of-range trap and not a read of a spare word.
            block = env[statement[2]]
            if statement[3] >= len(block):
                return Trap(OUT_OF_RANGE, "accumulator_boundary")
            out.append("%s=%d" % (statement[1], block[statement[3]]))
        elif kind == "say":
            value = ev(statement[1], env, out)
            if is_trap(value):
                return value
            out.append(value)
        elif kind == "bigjoin":
            # The join the runtime answers with: the pieces in order with the
            # separator between, which for two pieces is first, gap, second,
            # then the literal tail piece.
            out.append(statement[1] + "," + statement[2] + ",tail")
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
        elif kind == "aliashand":
            # The one-owner rule, driven into the state the checker cannot see.
            # The taken arm spends the cell it was given, and the read after
            # the two arms is a second hand-off, so the trap the runtime
            # answers with is the answer and nothing after it prints.
            shape, value = statement[1], statement[2]
            cell = Accumulator()
            if shape == "push":
                grown = cell.push(value)
                if is_trap(grown):
                    return grown
                frozen = grown.freeze()
                if is_trap(frozen):
                    return frozen
                out.append("alias_len=%d" % len(frozen))
                out.append("alias_first=%d" % frozen[0])
            else:
                frozen = cell.freeze()
                if is_trap(frozen):
                    return frozen
                out.append("alias_len=%d" % len(frozen))
            return cell.push(7)
    return None


def expected(statements, scope):
    """The bytes, status, and trap the program must produce."""
    env = {}
    out = Out()
    trap = run_statements(statements, env, out)
    text = "".join(line + "\n" for line in out)
    if trap is None:
        return text, 0, None
    return text + trap.message + "\n", 134, trap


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
    float_traps_seen = 0
    float_traps_generated = 0
    alias_traps_generated = 0
    alias_traps_seen = 0
    boundary_traps_generated = 0
    boundary_traps_seen = 0
    float_trap_counts = {label: 0 for _, label in FLOAT_TRAP_LABELS}
    feature_counts = {}
    with tempfile.TemporaryDirectory() as workdir:
        for n in range(count):
            rng = random.Random(seed0 + n)
            counter = [0]
            feature_statements, feature_scope, trap_statements, features = \
                gen_features(rng, counter)
            ordinary, scope = gen_statements(rng, rng.randrange(3, 8),
                                             feature_scope, 3, counter)
            statements = feature_statements + ordinary + trap_statements
            float_traps_generated += sum(
                1 for s in trap_statements if s[0] == "showf")
            alias_traps_generated += sum(
                1 for s in trap_statements if s[0] == "aliashand")
            # A boundary read is a read one past the block the freeze answered,
            # and it is the one selected trap that is not a hand-off.
            boundary_traps_generated += sum(
                1 for s in trap_statements if s[0] == "accpast")
            for name in features:
                feature_counts[name] = feature_counts.get(name, 0) + 1
            names = {name: name for name, _, _ in scope}
            src = source_of(statements, names)
            # The type aliases are written once per program, so this counts
            # the programs that carry aliases, not the alias declarations.
            if any(line.startswith("type ") for line in src.splitlines()):
                feature_counts["type_aliases"] = feature_counts.get(
                    "type_aliases", 0) + 1
            want_text, want_status, want_trap = expected(statements, names)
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
                if want_trap.origin == "float":
                    float_traps_seen += 1
                    for message, label in FLOAT_TRAP_LABELS:
                        if want_trap.message == message:
                            float_trap_counts[label] += 1
                            break
                elif want_trap.origin == "accumulator":
                    alias_traps_seen += 1
                elif want_trap.origin == "accumulator_boundary":
                    boundary_traps_seen += 1
    print("programs=%d traps_expected_and_seen=%d failures=%d"
          % (count, traps, len(failures)))
    print("float_traps_generated=%d float_traps_expected_and_seen=%d"
          % (float_traps_generated, float_traps_seen))
    print("float_trap_messages=" + ",".join(
        "%s:%d" % (label, float_trap_counts[label])
        for _, label in FLOAT_TRAP_LABELS))
    print("alias_traps_generated=%d alias_traps_expected_and_seen=%d"
          % (alias_traps_generated, alias_traps_seen))
    print("boundary_traps_generated=%d boundary_traps_expected_and_seen=%d"
          % (boundary_traps_generated, boundary_traps_seen))
    print("feature_programs=" + ",".join(
        "%s:%d" % (name, feature_counts.get(name, 0))
        for name in ["while", "floats", "recursion", "let_some", "spread",
                     "descending_for", "accumulator", "join", "type_aliases"]))
    for seed, why, src in failures[:3]:
        print("\n=== seed %d: %s" % (seed, why))
        print(src)
    return 1 if failures else 0


sys.exit(main())
