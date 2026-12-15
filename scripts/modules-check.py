#!/usr/bin/env python3
"""Battle test 7: the `use` graph.

Seventy-nine of the ninety-one programs in the corpus import a module, and
nothing tested the machinery they import through. No unit test names a cycle, no
gate names a missing file, and the duplicate a diamond produces was first seen in
this suite rather than in a test. The one construct the corpus now rests on was
the one construct with no coverage, and the class of bug it hunts is the one that
has recurred ten times here: a construct that introduces a scope replaces what a
reader needs rather than extending it. `use` introduces a scope.

Each probe writes a tree of files, runs the driver on one of them, and compares
an answer: either the bytes the program prints or a fragment of the message it
answers with. The expected answer is measured against the compiler as it stands,
never derived, because a probe whose answer is a guess proves nothing about the
language and something about the author.

Two answers in here are recorded rather than endorsed. A diamond import is
refused as a duplicate declaration, and a `use` written inside a block is
silently inert. Both are pinned so a change to either is a decision with a diff
rather than an accident nobody noticed.
"""
import pathlib
import shutil
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent
B = D / "target" / "battle-modules"
DRIVER = D / "target" / "debug" / "flintc"

results = []

# The runtime declarations a bare probe needs. The runtime table is in scope, so
# these are declarations a program is not obliged to write; writing them keeps a
# probe from failing for a reason the probe is not about.
BRIDGE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
])


def nl():
    return "fn nl(): unit { flint_rt_put_byte(10); }"


def probe(name, files, root, expect, args=("--run",)):
    """Write a tree, run one file of it, and compare the answer.

    `expect` is either `("out", "42")` for the bytes a program prints or
    `("say", "cycle")` for a fragment of the message it answers with.
    """
    here = B / name
    if here.exists():
        shutil.rmtree(here)
    here.mkdir(parents=True)
    for filename, text in files.items():
        target = here / filename
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
    try:
        r = subprocess.run(
            [str(DRIVER), root, *args],
            capture_output=True,
            stdin=subprocess.DEVNULL,
            timeout=240,
            cwd=str(here),
            text=True,
        )
    except subprocess.TimeoutExpired:
        results.append((name, "HANG", ""))
        return
    out = r.stdout.strip()
    err = r.stderr.strip()
    both = (out + "\n" + err).strip()
    kind, want = expect
    if kind == "out":
        good = r.returncode == 0 and out == want
        answer = out[:70]
    else:
        good = want in both
        answer = both.split("\n")[0][:70]
    results.append((name, "ok" if good else f"exit {r.returncode}", answer))


# ---------------------------------------------------------------- declarations
# A used file's declarations arrive in the using file's scope, which is the whole
# promise. Each of these checks one kind of declaration, because a scope that
# extends for a `let` and not for a `type` is the shape this class takes.

probe(
    "used_let_is_read",
    {"lib.fl": f"{BRIDGE}\nlet answer = 42;\n", "main.fl": f'use "lib.fl";\n{nl()}\nfn main(): unit {{ flint_rt_put_i64(answer); nl(); }}\nmain();'},
    "main.fl",
    ("out", "42"),
)

probe(
    "used_fn_is_called",
    {"lib.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n", "main.fl": f'use "lib.fl";\n{nl()}\nfn main(): unit {{ flint_rt_put_i64(seven()); nl(); }}\nmain();'},
    "main.fl",
    ("out", "7"),
)

probe(
    "used_type_is_built",
    {"lib.fl": "type Point = { x: int, y: int };\nfn mk(): Point { return { x: 3, y: 4 }; }",
     "main.fl": f'use "lib.fl";\nfn nl(): unit {{ flint_rt_put_byte(10); }}\nfn main(): unit {{ let p = mk(); flint_rt_put_i64(p.x + p.y); nl(); }}\nmain();'},
    "main.fl",
    ("out", "7"),
)

probe(
    "used_assert_passes",
    {"lib.fl": f'{BRIDGE}\nassert 1 + 1 == 2, "two";\n', "main.fl": f'use "lib.fl";\n{nl()}\nfn main(): unit {{ flint_rt_put_str("kept"); nl(); }}\nmain();'},
    "main.fl",
    ("out", "kept"),
)

probe(
    "used_assert_fails",
    {"lib.fl": f'{BRIDGE}\nassert 1 == 2, "one is not two";\n', "main.fl": f'use "lib.fl";\n{nl()}\nfn main(): unit {{ flint_rt_put_str("kept"); nl(); }}\nmain();'},
    "main.fl",
    ("say", "one is not two"),
)

# The used file is laid out before this file's own statements, so a `let` in it
# is initialised before the root reads it. A program that observed the other
# order would read a name before it holds anything.
probe(
    "used_let_is_initialised_first",
    {"lib.fl": f"{BRIDGE}\nfn nl(): unit {{ flint_rt_put_byte(10); }}\nlet built = 6 * 7;\n",
     "main.fl": 'use "lib.fl";\nfn main(): unit { flint_rt_put_i64(built); nl(); }\nmain();'},
    "main.fl",
    ("out", "42"),
)

# -------------------------------------------------------------------- chains
probe(
    "chain_of_twenty",
    {"c00.fl": f"{BRIDGE}\nfn nl(): unit {{ flint_rt_put_byte(10); }}\nfn v0(): int {{ return 0; }}\n"}
    | {f"c{i:02d}.fl": f'use "c{i-1:02d}.fl";\nfn v{i}(): int {{ return v{i-1}() + 1; }}\n' for i in range(1, 20)}
    | {"main.fl": 'use "c19.fl";\nfn main(): unit { flint_rt_put_i64(v19()); nl(); }\nmain();'},
    "main.fl",
    ("out", "19"),
)

# -------------------------------------------------------------------- cycles
probe("self_cycle", {"a.fl": 'use "a.fl";\nfn main(): unit {}\nmain();'}, "a.fl", ("say", "is a cycle"))

probe("two_file_cycle", {"a.fl": 'use "b.fl";\nfn main(): unit {}\nmain();', "b.fl": 'use "a.fl";\nfn x(): int { return 1; }'}, "a.fl", ("say", "is a cycle"))

probe(
    "three_file_cycle",
    {"a.fl": 'use "b.fl";\nfn main(): unit {}\nmain();', "b.fl": 'use "c.fl";\nfn x(): int { return 1; }', "c.fl": 'use "a.fl";\nfn y(): int { return 2; }'},
    "a.fl",
    ("say", "is a cycle"),
)

# A cycle the root is not part of: the root uses b, and b and c use each other.
probe(
    "cycle_below_the_root",
    {"a.fl": 'use "b.fl";\nfn main(): unit {}\nmain();', "b.fl": 'use "c.fl";\nfn x(): int { return 1; }', "c.fl": 'use "b.fl";\nfn y(): int { return 2; }'},
    "a.fl",
    ("say", "is a cycle"),
)

# -------------------------------------------------------------------- missing
probe("missing_file", {"a.fl": 'use "not-here.fl";\nfn main(): unit {}\nmain();'}, "a.fl", ("say", "cannot read"))
probe("empty_path", {"a.fl": 'use "";\nfn main(): unit {}\nmain();'}, "a.fl", ("say", "cannot read"))
probe("path_is_a_directory", {"a.fl": 'use "dir";\nfn main(): unit {}\nmain();', "dir/keep.txt": "x"}, "a.fl", ("say", "Is a directory"))
# A relative path is resolved against the file that writes it, so a file in a
# subdirectory reaches its neighbour with a bare name and reaches the parent
# with `..`. Both shapes are one tree here, because the rule is about the using
# file's directory and not about where the driver was started.
probe(
    "path_resolves_beside_the_using_file",
    {"sub/lib.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n",
     "sub/main.fl": 'use "lib.fl";\nfn nl(): unit { flint_rt_put_byte(10); }\nfn main(): unit { flint_rt_put_i64(seven()); nl(); }\nmain();'},
    "sub/main.fl",
    ("out", "7"),
)

probe(
    "path_reaches_the_parent_with_dots",
    {"top.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n",
     "sub/main.fl": 'use "../top.fl";\nfn nl(): unit { flint_rt_put_byte(10); }\nfn main(): unit { flint_rt_put_i64(seven()); nl(); }\nmain();'},
    "sub/main.fl",
    ("out", "7"),
)

# ------------------------------------------------------------------ duplicates
# Two names in one scope: the refusal that keeps a shared file a contract.
probe(
    "two_libs_one_name",
    {"a.fl": "fn nl(): unit { flint_rt_put_byte(10); }\n",
     "b.fl": "fn nl(): unit { flint_rt_put_byte(10); }\n",
     "main.fl": f'use "a.fl";\nuse "b.fl";\n{BRIDGE}\nfn main(): unit {{ nl(); }}\nmain();'},
    "main.fl",
    ("say", "`nl` is already declared"),
)

probe(
    "root_shadows_a_lib_name",
    {"a.fl": "fn nl(): unit { flint_rt_put_byte(10); }\n",
     "main.fl": f'use "a.fl";\nfn nl(): unit {{ flint_rt_put_byte(10); flint_rt_put_byte(10); }}\n{BRIDGE}\nfn main(): unit {{ nl(); }}\nmain();'},
    "main.fl",
    ("say", "`nl` is already declared"),
)

# The diamond. Two libraries that share a third see its declarations once, so a
# shared file can import another shared file and a program can import both. This
# was refused as a duplicate until the expansion learned to tell a file it is
# walking now from a file it has already laid out: `open` is the chain, `laid` is
# every file read so far, and a second path to a laid-out one contributes
# nothing. Two programs print through `shared`, so a diamond that laid it out
# twice would refuse rather than answer 5.
probe(
    "diamond_answers",
    {"d.fl": "fn shared(): int { return 1; }\n",
     "b.fl": 'use "d.fl";\nfn b(): int { return shared() + 1; }',
     "c.fl": 'use "d.fl";\nfn c(): int { return shared() + 2; }',
     "main.fl": f'use "b.fl";\nuse "c.fl";\n{BRIDGE}\nfn main(): unit {{ flint_rt_put_i64(b() + c()); }}\nmain();'},
    "main.fl",
    ("out", "5"),
)

# A cycle is not a diamond, and the two answers must not collapse into each
# other. Here the shared file uses one of the libraries that uses it, so the
# chain closes while it is being walked.
probe(
    "cycle_through_the_shared_file",
    {"d.fl": 'use "b.fl";\nfn shared(): int { return 1; }',
     "b.fl": 'use "d.fl";\nfn b(): int { return shared() + 1; }',
     "c.fl": 'use "d.fl";\nfn c(): int { return shared() + 2; }',
     "main.fl": f'use "b.fl";\nuse "c.fl";\n{BRIDGE}\nfn main(): unit {{ flint_rt_put_i64(b() + c()); }}\nmain();'},
    "main.fl",
    ("say", "is a cycle"),
)

# The same file used twice is the diamond's smallest case, and it answers
# because the second layout is skipped rather than duplicated.
probe(
    "one_file_used_twice",
    {"d.fl": "fn shared(): int { return 1; }\n",
     "main.fl": f'use "d.fl";\nuse "d.fl";\n{BRIDGE}\nfn main(): unit {{ flint_rt_put_i64(shared()); }}\nmain();'},
    "main.fl",
    ("out", "1"),
)

# Three deep, so the shared file's own declarations are already laid out when
# the second branch reaches it.
probe(
    "diamond_three_deep",
    {"leaf.fl": "fn leaf(): int { return 5; }\n",
     "m1.fl": 'use "leaf.fl";\nfn mid(): int { return leaf() + 1; }',
     "m2.fl": 'use "leaf.fl";\nfn mid2(): int { return leaf() + 2; }',
     "main.fl": f'use "m1.fl";\nuse "m2.fl";\n{BRIDGE}\nfn main(): unit {{ flint_rt_put_i64(mid() + mid2()); }}\nmain();'},
    "main.fl",
    ("out", "13"),
)

# A diagnostic from a `use` names the file that wrote the `use`, because a cycle
# through a library closes in the library and a reader sent to the root is sent
# to a line that holds neither the use nor the reason.
probe(
    "a_failure_names_the_file_that_wrote_it",
    {"root.fl": "let pad = 1;\nlet pad2 = 2;\nlet pad3 = 3;\nuse \"lib.fl\";\nfn main(): unit {}\nmain();\n",
     "lib.fl": "let one = 1;\nlet two = 2;\nuse \"root.fl\";\nfn x(): int { return 1; }\n"},
    "root.fl",
    ("say", "lib.fl:3,1"),
)

# --------------------------------------------------------------------- scope
# A `use` written where a statement is legal but where the expansion does not
# look used to be silently inert. The grammar accepted it, the expansion walked
# the top level only, and the checker had nothing to refuse, so a program that
# wrote one ran with no error and without the names it asked for -- a program
# that believed something untrue about itself. It is refused now, in a function
# body and in every block, because an import that adds nothing is a lie the
# compiler was willing to keep.
probe(
    "use_inside_a_function_is_refused",
    {"lib.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n",
     "main.fl": 'fn main(): unit { use "lib.fl"; flint_rt_put_i64(seven()); nl(); }\nmain();'},
    "main.fl",
    ("say", "E_USE_NOT_AT_TOP_LEVEL"),
)

probe(
    "use_inside_a_block_is_refused",
    {"lib.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n",
     "main.fl": 'fn main(): unit { if (1 == 1) { use "lib.fl"; flint_rt_put_i64(seven()); }; }\nmain();'},
    "main.fl",
    ("say", "E_USE_NOT_AT_TOP_LEVEL"),
)

probe(
    "use_inside_a_loop_is_refused",
    {"lib.fl": f"{BRIDGE}\nfn seven(): int {{ return 7; }}\n",
     "main.fl": 'fn main(): unit { for i in 0..2 { use "lib.fl"; flint_rt_put_i64(seven()); }; }\nmain();'},
    "main.fl",
    ("say", "E_USE_NOT_AT_TOP_LEVEL"),
)

# ---------------------------------------------------------------------- print
# The canonical print shows the file as it was written, with its uses, so a round
# trip reproduces the import rather than the flattened tree.
probe(
    "print_shows_the_use_as_written",
    {"lib.fl": f"{BRIDGE}\nfn nl(): unit {{ flint_rt_put_byte(10); }}\nlet answer = 42;\n",
     "main.fl": 'use "lib.fl";\nfn main(): unit { flint_rt_put_i64(answer); nl(); }\nmain();'},
    "main.fl",
    ("say", 'use "lib.fl";'),
    args=("--print",),
)

for name, verdict, answer in results:
    mark = "ok  " if verdict == "ok" else "FAIL"
    print(f"{mark} {name:<34} {verdict:<12} {answer}")
bad = [r for r in results if r[1] != "ok"]
print(f"\n{len(results) - len(bad)}/{len(results)} clean")
if not bad:
    print("no answer here is recorded rather than endorsed: the diamond answers, "
          "and a use inside a block is refused")
raise SystemExit(1 if bad else 0)