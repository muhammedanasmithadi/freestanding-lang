#!/usr/bin/env python3
"""The spec's own gate: every example in docs/SPEC.md must hold.

A specification is prose until the day prose and implementation disagree, and
after that day it is prose nobody can trust. Every spec in the world has that
day; the ones that have not had it yet are the ones nobody has read closely.

Flint's answer is to make the day impossible. Every `flint` block in SPEC.md is a
complete, self-contained program, and the block that follows it holds the exact
bytes the program must print. This gate walks the pairs, compiles each program,
runs it on the host, and compares. A block that does not compile is a spec that
claims a program exists and does not. A block that prints something else is a
spec that describes a language this is not.

The examples carry their own bridge declarations, because a spec is read by a
person who has not yet agreed to import a prelude.

Exit codes
  0  every example compiles, runs, and prints exactly what the spec claims
  1  a named example disagrees, or the file's shape is not what the gate expects
"""
import pathlib
import re
import subprocess
import sys
import tempfile

D = pathlib.Path(__file__).resolve().parent.parent
SPEC = D / "docs" / "SPEC.md"
DRIVER = D / "target" / "debug" / "flintc"

# A pair: the program, then the answer it must produce. Two kinds of answer
# exist, because a specification that documents a refusal has to gate it or it is
# prose about a rule nobody checks.
#
#   ```text       the program runs and prints exactly these bytes, exiting zero
#   ```refused    the program is refused with exactly this diagnostic
#   ```traps      the program traps, with 134, and prints exactly these bytes
#   ```exits-N    the program prints these bytes and exits with status N
#
# Four kinds because a status is part of an answer: a program that prints the
# same bytes and exits zero is a different program, and `flint_rt_exit_with` is
# the one place a program chooses its own. A spec that documents a status has to
# check the status, or it is documenting a print.
#
# A refusal carries the path it was found in, and the path is a temporary one,
# so it is normalised away: the spec states the diagnostic, not the directory.
PAIR = re.compile(
    r"```flint\n(.*?)```\s*\n```(text|refused|traps|exits-\d+)\n(.*?)```", re.S
)
STATUS = re.compile(r"^exits-(\d+)$")
DIAGNOSTIC = re.compile(r"^[\w./-]+\.fl:\d+,\d+: ")
BLOCK = re.compile(r"```flint\n.*?```", re.S)
# A multi-file example names its files. `// file: main.fl` is the root, and the
# others sit beside it, because a module rule cannot be stated with one file.
FILES = re.compile(r"^// file:\s*(\S+)\s*$", re.M)


def split_files(program: str):
    """(root name, {name: text}) for a block that may hold several files."""
    marks = list(FILES.finditer(program))
    if not marks:
        return "main.fl", {"main.fl": program}
    files = {}
    for index, mark in enumerate(marks):
        start = mark.end()
        end = marks[index + 1].start() if index + 1 < len(marks) else len(program)
        files[mark.group(1)] = program[start:end]
    if "main.fl" not in files:
        return None, None
    return "main.fl", files


def run(path: pathlib.Path) -> tuple:
    r = subprocess.run(
        [str(DRIVER), str(path), "--run"],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=120,
        cwd=str(D),
        text=True,
    )
    return r.returncode, r.stdout, r.stderr


def first_diagnostic(out: str, path: pathlib.Path, err: str = "") -> str:
    """The diagnostic's first line, with the path it was found in removed.

    Two shapes exist: a checker diagnostic carries a code and a position, and a
    `use` failure carries a file, a position, and no code at all. Both are
    diagnostics, and a gate that looks for only the first one answers nothing
    for the second.
    """
    for line in (out + "\n" + err).split("\n"):
        if line.startswith("E_") or DIAGNOSTIC.match(line):
            # The directory an example lives in is a temporary one, and a spec
            # names the file rather than the path it was found under.
            return line.replace(str(path), "the program").replace(
                "the program/", ""
            )
    return out.split("\n")[0] if out else ""


def main() -> int:
    if not SPEC.exists():
        print(f"FAIL {SPEC} does not exist, and there is nothing to check")
        return 1
    text = SPEC.read_text()
    # Every program block must be answered, and an unanswered one is a spec that
    # makes a claim it cannot check -- which is the failure this gate exists to
    # name. The count of blocks and the count of pairs must be equal.
    blocks = BLOCK.findall(text)
    pairs = PAIR.findall(text)
    if not pairs:
        print(f"FAIL {SPEC} holds no example-and-answer pairs, so the gate proves nothing")
        return 1
    if len(blocks) != len(pairs):
        print(f"FAIL {len(blocks)} program blocks and {len(pairs)} answered pairs:")
        print(f"     a program block with no answer after it is a claim nothing checks")
        return 1

    work = pathlib.Path(tempfile.mkdtemp(dir=D / "target", prefix="spec-"))
    bad = []
    checked = 0
    for index, (program, kind, answer) in enumerate(pairs, start=1):
        root, files = split_files(program)
        if files is None or root is None:
            bad.append((index, "names no main.fl", "a multi-file example names its root"))
            continue
        path = work / f"example_{index:02}"
        path.mkdir(parents=True)
        for name, text in files.items():
            (path / name).write_text(text)
        code, out, err = run(path / root)
        want = answer.rstrip("\n")
        if kind == "refused":
            checked += 1
            got = first_diagnostic(out, path, err)
            if code == 0:
                bad.append((index, "ran, and the spec says it must be refused", ""))
            elif got != want:
                bad.append((index, "refused with a different diagnostic", ""))
                print(f"    want: {want[:100]!r}")
                print(f"    have: {got[:100]!r}")
            continue
        if kind == "traps":
            checked += 1
            got = out.rstrip("\n")
            if code != 134:
                bad.append((index, f"exit {code}, and a trap answers 134", ""))
            elif got != want:
                bad.append((index, f"printed {len(got)} of {len(want)} bytes", ""))
                print(f"    want: {want[:100]!r}")
                print(f"    have: {got[:100]!r}")
            continue
        if kind.startswith("exits-"):
            checked += 1
            want_status = int(STATUS.match(kind).group(1))
            got = out.rstrip("\n")
            if code != want_status:
                bad.append((index, f"exit {code}, and the spec says {want_status}", ""))
            elif got != want:
                bad.append((index, f"printed {len(got)} of {len(want)} bytes", ""))
                print(f"    want: {want[:100]!r}")
                print(f"    have: {got[:100]!r}")
            continue
        checked += 1
        got = out.rstrip("\n")
        if code != 0:
            bad.append((index, f"exit {code}", first_diagnostic(out, path, err)[:70]))
        elif got != want:
            bad.append((index, f"printed {len(got)} of {len(want)} bytes", ""))
            print(f"    want: {want[:100]!r}")
            print(f"    have: {got[:100]!r}")
    subprocess.run(["rm", "-rf", str(work)])

    total = len(pairs)
    kinds = {k: sum(1 for _, kind, _ in pairs if kind == k) for k in ("refused", "traps")}
    parts = [f"{total} examples"]
    for name, count in kinds.items():
        if count:
            parts.append(f"{count} {name}")
    print(f"examples checked : {', '.join(parts)}")
    if bad:
        for index, why, detail in bad:
            print(f"FAIL {index:02} {why} {detail}")
        print(f"\n{total - len(bad)}/{total} hold, and a spec that drifts fails here")
        return 1
    print(f"\nall {total} examples compile, run, and print exactly what SPEC.md claims")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())