"""Sweep the widened prelude through the corpus.

The prelude holds eight helpers now, and the measurement said which eight: five
shapes the corpus writes out in twenty-seven to thirty-one files, and three
that were already there. A program is swept when every helper it defines is
byte-identical to the prelude's, which is the same rule the first sweep used and
the one that keeps `use` honest: a local definition of an imported name is a
duplicate-declaration error, so a program that wants its own shape under one of
these names keeps it and is left alone.

The count the measurement promised: 115 definitions. The renames before this
brought it to all of them, because the four files whose `show` meant something
else now spell it `show_b`, `put_line` or `put_i`, and the twenty-seven that
spelled `say` as `words` call `say`.
"""
import pathlib
import re
import sys

D = pathlib.Path(__file__).resolve().parent.parent
PRELUDE = D / "examples" / "design" / "prelude.fl"

DECL = re.compile(r"^fn\s+(\w+)\s*\(", re.M)


def defs(text):
    """name -> (signature, body) for every function definition."""
    out, lines, i = {}, text.split("\n"), 0
    while i < len(lines):
        m = DECL.match(lines[i])
        if m:
            j, depth, opened = i, 0, False
            while j < len(lines):
                if "{" in lines[j]:
                    opened = True
                depth += lines[j].count("{") - lines[j].count("}")
                j += 1
                if opened and depth == 0:
                    break
            block = "\n".join(lines[i:j])
            brace = block.index("{")
            out[m.group(1)] = (
                (i, j),
                block[:brace].strip(),
                block[brace + 1 : block.rindex("}")].strip(),
            )
            i = j
            continue
        i += 1
    return out


def main():
    want = defs(PRELUDE.read_text())
    apply = "--apply" in sys.argv
    touched = 0
    removed = 0
    left = []
    for path in sorted(D.glob("examples/**/*.fl")):
        if path.name == "prelude.fl":
            continue
        text = path.read_text()
        if "prelude.fl\"" in text:
            continue
        have = defs(text)
        # identical means the same signature and the same body, byte for byte
        same = [
            n
            for n, (span, sig, body) in have.items()
            if n in want
            and want[n][1] == sig
            and want[n][2] == body
        ]
        differing = [
            n
            for n, (span, sig, body) in have.items()
            if n in want and (want[n][1] != sig or want[n][2] != body)
        ]
        if differing:
            left.append((path.relative_to(D), differing))
            continue
        if not same:
            continue
        lines = text.split("\n")
        for n in sorted(same, key=lambda n: -have[n][0][0]):
            lines[have[n][0][0] : have[n][0][1]] = []
        rel = path.relative_to(D / "examples").parent
        prefix = "../" if str(rel) != "." else ""
        use = f'use "{prefix}design/prelude.fl";'
        at = 0
        while at < len(lines) and (
            lines[at].strip().startswith("//") or not lines[at].strip()
        ):
            at += 1
        lines.insert(at, use)
        touched += 1
        removed += len(same)
        if apply:
            path.write_text("\n".join(lines))
        print(
            f"  {'swept' if apply else 'would sweep':<12} {len(same):>2} from "
            f"{path.relative_to(D)}"
        )
    print(f"\n{touched} programs, {removed} definitions")
    if left:
        print(f"\nleft alone, {len(left)} programs that spell a name their own way:")
        for f, d in left:
            print(f"    {f}: {', '.join(d)}")
    if not apply:
        print("\npass --apply to write")


if __name__ == "__main__":
    main()