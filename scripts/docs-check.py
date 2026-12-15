#!/usr/bin/env python3
"""The documents' counts, checked against the repository.

`spec-check.py` keeps `docs/SPEC.md` honest by executing its examples. This gate
keeps the prose honest about numbers, because a claim like "23 gates" that nobody
checks is a claim that ages silently, and a reader who trusts one wrong number
stops trusting the rest of the document.

Each claim below names the file, a pattern whose **single** capture group is the
number as the document states it, and which count that must equal. A claim not
listed is not checked, which is a smaller statement than one left to drift.

Exit codes
  0  every counted claim matches the repository
  1  a named claim disagrees, or the claim is no longer in the file
"""
import pathlib
import re
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent

# (file, pattern with one capture group, which count, what the claim is called)
CLAIMS = [
    ("README.md", r"runs all (\d+) of them", "spec examples", "the spec's examples"),
    ("README.md", r"(\d+) tests", "tests", "the test count"),
    ("README.md", r"(\d+) gates", "gates", "the gate count"),
    ("README.md", r"(\d+) programs", "corpus programs", "the corpus size"),
    ("README.md", r"(\w+) programs are ported", "ported programs", "the port count"),
    ("README.md", r"(\w+) bare-metal scheduler", "bare programs", "the scheduler count"),
    ("README.md", r"(\d+) commits", "commits", "the commit count"),
    ("README.md", r"other (\w+) `\.py` files", "generator scripts",
     "the generator count"),
    ("docs/COMPATIBILITY.md", r"all (\d+) bridge symbols", "runtime entries", "the bridge table"),
    ("docs/COMPATIBILITY.md", r"the (\w+) ports", "ported programs", "the port count"),
    ("docs/PLAN.md", r"(\d+) workspace tests", "tests", "the test count"),
    ("docs/PLAN.md", r"(\d+) gates", "gates", "the gate count"),
    ("docs/PLAN.md", r"spec-check\.py`?, (\d+) examples", "spec examples",
     "the spec's examples"),
]

WORDS = {
    "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6,
    "seven": 7, "eight": 8, "nine": 9, "ten": 10, "eleven": 11,
    "twelve": 12, "thirteen": 13, "fourteen": 14, "fifteen": 15,
    "sixteen": 16, "seventeen": 17, "eighteen": 18, "nineteen": 19,
    "twenty": 20,
}


def sh(command: str) -> str:
    r = subprocess.run(command, shell=True, capture_output=True, text=True, cwd=str(D))
    return r.stdout.strip()


def commit_count() -> str:
    """The number of commits in the history, including the one under construction.

    The README's commit count is written inside the commit that changes it, so
    the tree holds the number that commit will publish. Before it lands, the
    history is one commit short of the number the tree claims, and the count
    here adds that commit back.

    Bytecode is not a change a person meant to make: the compiled copies of
    the check scripts are tracked in the repository, and one of them being
    rebuilt is not a commit waiting to happen.
    """
    commits = int(sh("git rev-list --count HEAD"))
    pending = sh("git status --porcelain | grep -v '\\.pyc$'")
    if pending:
        commits += 1
    return str(commits)


def counts() -> dict:
    spec = (D / "docs" / "SPEC.md").read_text()
    tests = subprocess.run(
        ["cargo", "test", "--workspace", "--manifest-path",
         str(D / "Cargo.toml")],
        capture_output=True, text=True, cwd=str(D),
    )
    if tests.returncode != 0:
        # A test run that stopped early still prints the results of the suites
        # that did run, and counting those would make the gate report a
        # smaller number than the repository holds. The box has an
        # intermittent fault that fails a test for no reason, so a failed run
        # is a fact about the run, not about the test count.
        print("the workspace tests did not all pass, so the test count is not a count")
        print(tests.stdout[-3000:])
        print(tests.stderr[-2000:])
        raise SystemExit(1)
    passed = re.findall(r"^test result: ok\. (\d+) passed", tests.stdout, re.M)
    return {
        "spec examples": str(len(re.findall(r"```(?:text|refused|traps|exits-\d+)\n", spec))),
        "tests": str(sum(int(n) for n in passed)),
        "gates": str(len(list(D.glob("scripts/*-check.sh")) + list(D.glob("scripts/*-check.py")))),
        "corpus programs": sh("find examples -name '*.fl' | wc -l"),
        "commits": commit_count(),
        # The scripts that write files rather than check them. The count names
        # the claim, because a reader who trusts one wrong number stops
        # trusting the rest of the document.
        "generator scripts": str(len(list(D.glob("scripts/*.py")))
                                 - len(list(D.glob("scripts/*-check.py")))),
        # The directory holds five ports, the generated table and case corpus
        # they read, and the matcher library the soc port was split into. Only
        # the first are ports.
        "ported programs": str(len([
            p for p in (D / "examples" / "ported").glob("*.fl")
            if p.name not in ("socs.fl", "extract_cases.fl", "soc_match.fl")
        ])),
        # The directory holds the bare-metal scheduler, a program that drives a
        # serial port itself, and a program that polls a mailbox. The README
        # claims a count of schedulers, so the count names the claim: a bare
        # program that is not a scheduler does not make the claim false, it
        # makes this count wrong.
        "bare programs": str(len([
            p for p in (D / "examples" / "bare").glob("*.fl")
            if p.name not in ("ports.fl", "while.fl")
        ])),
        # A symbol is a `symbol: "name"` entry. The word also appears in a doc
        # comment, in the struct field that holds one, and in the parameter of
        # the function that looks one up -- three lines that are not symbols. A
        # count that takes all four answers 43 for a table of 40, and the doc
        # was edited to match the three-line error, which is the failure this
        # gate exists to prevent running backwards.
        "runtime entries": sh(
            "grep -c 'symbol: \"' crates/flint-check/src/runtime.rs"
        ),
    }


def as_number(stated: str) -> int:
    # `dict.get` evaluates its default eagerly, so a spelled-out word raises on
    # the `int` it will never need. Membership is checked first.
    word = stated.lower()
    if word in WORDS:
        return WORDS[word]
    return int(stated)


def main() -> int:
    have = counts()
    print("counted from the repository:")
    for name, value in have.items():
        print(f"  {name:<18} {value}")

    bad = []
    for name, pattern, key, label in CLAIMS:
        text = re.sub(r"\s+", " ", (D / name).read_text())
        match = re.search(pattern, text)
        if not match:
            bad.append((name, label, "the claim is no longer in the file"))
            continue
        stated = as_number(match.group(1))
        actual = int(have[key])
        if stated != actual:
            bad.append((name, label, f"the document says {match.group(1)}, the repository has {actual}"))

    print()
    if bad:
        for name, label, why in bad:
            print(f"FAIL {name}: {label} — {why}")
        print("\nA number in a document is a claim, and an unchecked claim drifts.")
        return 1
    print(f"all {len(CLAIMS)} counted claims match the repository")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())