"""Replace the prelude's helpers, defined inline, with a use of the prelude.

Thirty-six programs define nl, say, show, show_b or sp with exactly the words
the prelude uses. Replacing each with `use "<path>"` removes the duplication
without changing what the program means, because the prelude's helpers are the
same functions.

A program is swept only when every helper it defines is identical to the
prelude's. A program that defines a differing show is left alone, because the
prelude's show would arrive before it and the two would be a duplicate
declaration rather than an override.

The path is relative to the file being swept, because that is the rule `use`
resolves by.
"""
import pathlib
import re
import sys

D = pathlib.Path(__file__).resolve().parent.parent
PRELUDE = D / "examples/design/prelude.fl"


def defs(text):
    """Every function definition in a text, with its exact source."""
    out = {}
    lines = text.split("\n")
    i = 0
    while i < len(lines):
        match = re.match(r"fn\s+(\w+)\s*\(", lines[i])
        if match:
            j, depth = i, 0
            while j < len(lines):
                depth += lines[j].count("{") - lines[j].count("}")
                j += 1
                if depth == 0 and j > i:
                    break
            out[match.group(1)] = (i, j)
            i = j
            continue
        i += 1
    return out


def sweep(path, want_defs):
    text = path.read_text()
    have = defs(text)
    drop = sorted(
        (span for name, span in have.items() if name in want_defs),
        key=lambda span: -span[0],
    )
    if not drop:
        return None
    lines = text.split("\n")
    for start, end in drop:
        del lines[start:end]
    rel = pathlib.Path(path).relative_to(D / "examples").parent
    use = "use \"" + ("../" if rel != pathlib.Path(".") else "") + "design/prelude.fl\";"
    # The use goes above the first thing that is not a comment, because a
    # comment about the file belongs at the top of the file.
    at = 0
    while at < len(lines) and (lines[at].strip().startswith("//") or not lines[at].strip()):
        at += 1
    lines.insert(at, use)
    return "\n".join(lines), len(drop)


def main():
    prelude = PRELUDE.read_text()
    want = set(defs(prelude))
    apply = "--apply" in sys.argv
    touched = 0
    for path in sorted(D.glob("examples/**/*.fl")):
        if path.name == "prelude.fl":
            continue
        have = defs(path.read_text())
        defined = [name for name in want if name in have]
        if not defined or any(
            path.read_text().split("\n")[v[0]:v[1]] != prelude.split("\n")[w[0]:w[1]]
            for name, (v, w) in ((n, (have[n], defs(prelude)[n])) for n in defined)
        ):
            continue
        result = sweep(path, want)
        if result is None:
            continue
        new, count = result
        touched += 1
        if apply:
            path.write_text(new)
        print(f"  {'swept' if apply else 'would sweep'} {count} from {path.relative_to(D)}")
    print(f"\n{touched} programs")
    if not apply:
        print("pass --apply to write")


if __name__ == "__main__":
    main()