#!/usr/bin/env python3
"""The arena wall, measured and gated.

A block built one element at a time is rebuilt at every step, so building one of
`n` elements allocates `1 + 2 + ... + n` words. With a two MiB arena the sum
crosses the ceiling at 722, which means **a program cannot build a list of 722
items by appending.** That is not a constant factor and not a performance note;
it is the largest list the append build can hold. One MiB was the size before
2026-12-17; the wall it held then sat between 500 and 600, and the arena grew
because `extract.fl` peaked at 1,029,528 bytes, 98.2% of one MiB.

The evidence for that shape is Erlang's efficiency guide, whose DO/DON'T examples
are all loop-accumulator functions and which says outright that `++` *"copies its
left-hand side operand"* so *"the growing result is copied repeatedly, leading to
quadratic complexity."* Clojure's transients doc says the same thing in the other
direction: *"you simply can't get as fast using only pure functions and immutable
data."*

This gate proves the wall still stands and names the number it stands at. The
hatch that removes it is a counted-loop accumulator, and the reason it is not a
patch is measured here too: a block's values are bump-allocated with exactly
`count` words, so there is no spare word for a push to write into. Removing the
wall takes a capacity-carrying block, which is a representation change, and a
representation change is a 1.0 by this project's own promise.

The gate also proves the other half: a block built with `block_append` answers a
new block and leaves the one it was given alone. When the hatch lands, that
property must survive it.

The one thing this gate does not measure is what a build costs, because a
program cannot ask the arena how many bytes it has handed out. Sharing and
copying answer the same bytes either way, so the differential fuzzer cannot tell
them apart and neither can this gate: the only witness is the byte count itself,
and that is asserted where it is measured, in `crates/flint-rt`'s own tests --
35,600 bytes for 600 elements, 48,400 for a thousand, one pair for the freeze.

The hatch is the counted-loop accumulator: a capacity-carrying block a program
pushes into and freezes. The wall moves because an accumulator widens by
doubling instead of rebuilding, so the bytes it costs are one cell per push, one
buffer per doubling, and the pair the freeze answers. Measured, a build of 600
costs 35,600 bytes of the two megabytes, and a build of 1000 costs 48,400,
where `block_append` cannot pass 721 at all.

Exit codes
  0  the wall stands where it is measured to, and append still answers a new block
  1  a case disagrees with the measured answer
"""
import pathlib
import subprocess
import sys
import tempfile

D = pathlib.Path(__file__).resolve().parent.parent
DRIVER = D / "target" / "debug" / "flintc"

# A block built by append. The second argument is what it must answer.
# The 721/722 pair is the measured wall in the two MiB arena.
CASES = [
    (200, "ok"),
    (400, "ok"),
    (500, "ok"),
    (721, "ok"),
    (722, "trapped"),
    (800, "trapped"),
    (1000, "trapped"),
]

# The same sizes, built with the accumulator the hatch opens. The wall is the
# append path's, and the accumulator walks past it; the ceiling here is the
# guest stack rather than the arena, because a build is a recursion and one
# frame is a few dozen bytes of the quarter megabyte.
ACCUMULATOR_CASES = [(600, "ok"), (1000, "ok"), (2000, "ok")]

PROGRAM = """
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_block_append(b: [int], v: int): [int] {}
fn flint_rt_block_len(b: [int]): int {}
fn build(n: int, i: int, acc: [int]): [int] {
    if i >= n {
        return acc;
    };
    return build(n, i + 1, flint_rt_block_append(acc, i));
}
fn main(): unit {
    let got: [int] = build({n}, 0, []);
    flint_rt_put_i64(flint_rt_block_len(got));
    nl();
    flint_rt_put_i64((got)[{n} - 1]);
    nl();
}
main();
"""

# A block built by the accumulator the hatch opens. The bounds read and the
# length answer are the append program's, so the two answers are comparable
# size for size.
ACCUMULATOR = """
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_block_len(b: [int]): int {}
fn build(n: int, i: int, acc: transient(int)): [int] {
    if i >= n {
        return flint_rt_transient_freeze(acc);
    };
    return build(n, i + 1, flint_rt_transient_push(acc, i));
}
fn main(): unit {
    let got: [int] = build({n}, 0, flint_rt_transient_new());
    flint_rt_put_i64(flint_rt_block_len(got));
    nl();
    flint_rt_put_i64((got)[{n} - 1]);
    nl();
}
main();
"""

# The other half of the promise: append answers a new block.
UNTOUCHED = """
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn flint_rt_block_append(b: [int], v: int): [int] {}
fn flint_rt_block_len(b: [int]): int {}
fn main(): unit {
    let xs: [int] = [10, 20];
    let ys: [int] = flint_rt_block_append(xs, 30);
    flint_rt_put_i64(flint_rt_block_len(xs));
    nl();
    flint_rt_put_i64(flint_rt_block_len(ys));
    nl();
    flint_rt_put_i64((ys)[2]);
    nl();
}
main();
"""
UNTOUCHED_WANT = "2\n3\n30"


def run(source: str, work: pathlib.Path, name: str):
    path = work / name
    path.write_text(source)
    try:
        r = subprocess.run(
            [str(DRIVER), str(path), "--run"],
            capture_output=True,
            stdin=subprocess.DEVNULL,
            timeout=300,
            cwd=str(D),
            text=True,
        )
    except subprocess.TimeoutExpired:
        return None, "HANG", ""
    return r.returncode, r.stdout, r.stderr


def main() -> int:
    work = pathlib.Path(tempfile.mkdtemp(dir=D / "target", prefix="arena-"))
    bad = []
    trapped = ok = 0
    for size, want in CASES:
        code, out, err = run(PROGRAM.replace(chr(123)+"n"+chr(125), str(size)), work, f"build_{size}.fl")
        trapped_now = code == 134 and "arena is exhausted" in (out + err)
        answered = code == 0 and out.rstrip("\n") == f"{size}\n{size - 1}"
        if want == "trapped":
            if trapped_now:
                trapped += 1
            else:
                bad.append((size, f"should trap, and answered {out.strip()[:40]}"))
        elif answered:
            ok += 1
        else:
            bad.append((size, f"should answer {size}, and gave exit {code} {out.strip()[:40]}"))
    print(f"built by append   : {ok} sizes answer, {trapped} trap")
    for size, why in bad:
        print(f"FAIL {size}: {why}")

    built = trapped_by_append = 0
    for size, want in ACCUMULATOR_CASES:
        code, out, err = run(
            ACCUMULATOR.replace(chr(123)+"n"+chr(125), str(size)), work, f"acc_{size}.fl"
        )
        answered = code == 0 and out.rstrip("\n") == f"{size}\n{size - 1}"
        if answered:
            built += 1
        else:
            bad.append((size, f"the accumulator should answer {size}, and gave exit {code} {out.strip()[:40]}"))
    print(f"built by accumulator: {built} sizes answer, where append cannot hold 722")

    code, out, err = run(UNTOUCHED, work, "untouched.fl")
    if code == 0 and out.rstrip("\n") == UNTOUCHED_WANT:
        print("append is pure    : a new block, and the given one untouched")
    else:
        bad.append((0, f"append changed the given block: {out.strip()[:60]}"))
        print("FAIL append is not pure")

    subprocess.run(["rm", "-rf", str(work)])
    print()
    if bad:
        print("the arena wall is not where it is measured to be, which means")
        print("either the arena grew or block_append stopped copying")
        return 1
    print(f"the wall stands: a block built one element at a time holds 721 and")
    print("cannot hold 722, and append still answers a new block")
    print("the hatch holds: the same build by accumulator answers 600, 1000, and")
    print("2000, because it widens by doubling instead of rebuilding")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())