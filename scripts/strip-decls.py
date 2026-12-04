"""Strip the runtime declarations a program does not need.

The runtime is in scope: the checker holds the table of signatures the runtime
answers, so a program calls flint_rt_put_str without declaring it, and a wrong
declaration is refused rather than accepted. Most of the corpus declares them
anyway, which is seventy-one files carrying words the compiler already has.

A declaration is removed only when it is empty-bodied and its name is in the
table, because an empty body is what makes it a declaration of a runtime symbol
rather than a definition of a function, and a name outside the table is not the
runtime's to answer.

The script prints what it would remove before it removes anything, and the
caller re-runs every gate afterwards, because a change that touches seventy-one
files is a change that can break one of them quietly.
"""
import re
import pathlib
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent
RUNTIME = D / "crates/flint-check/src/runtime.rs"

DECL = re.compile(r'^\s*fn\s+(flint_rt_[A-Za-z0-9_]+)\s*\(')


def table_names():
    text = RUNTIME.read_text()
    return set(re.findall(r'symbol:\s*"(flint_rt_[A-Za-z0-9_]+)"', text))


def strip(text, names):
    """The text with its empty runtime declarations removed, and how many."""
    lines = text.split("\n")
    out, i, removed = [], 0, []
    while i < len(lines):
        match = DECL.match(lines[i])
        if match and match.group(1) in names:
            # An empty body is the closing brace after the opening one, with
            # only blank lines between.
            j = i + 1
            while j < len(lines) and lines[j].strip() == "":
                j += 1
            if j < len(lines) and lines[j].strip() == "}":
                removed.append(match.group(1))
                i = j + 1
                continue
        out.append(lines[i])
        i += 1
    return "\n".join(out), removed


def main():
    names = table_names()
    print(f"{len(names)} symbols in the runtime table")
    apply = "--apply" in sys.argv
    touched = 0
    total = 0
    for path in sorted(D.glob("examples/**/*.fl")):
        text = path.read_text()
        new, removed = strip(text, names)
        if not removed:
            continue
        touched += 1
        total += len(removed)
        if apply:
            path.write_text(new)
        print(f"  {'removed' if apply else 'would remove'} {len(removed):>2} from {path.relative_to(D)}")
    print(f"\n{touched} files, {total} declarations")
    if not apply:
        print("pass --apply to write")


if __name__ == "__main__":
    main()