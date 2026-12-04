"""Fold a file's own helper onto the prelude's, when the two print the same bytes.

The first sweep left a file holding the prelude import and its own helper,
because the helper was not one the prelude held. Widening the prelude to hold it
turned that into a duplicate declaration in five files: they spell `show_f` out
longhand while the prelude composes it from `label`, so the two bodies differ as
text and answer the same bytes.

The rule is the bytes. The before is the file as it stood before the prelude
widened -- its own helper and no import -- and the after is the file with the
helper's definition removed. A file whose helper prints something else keeps it,
which is the only case where the two are not the same function spelled twice.

A before that is a diagnostic is a file the widening broke, and the fold is its
repair, so a diagnostic before is not a reason to keep anything.

`combined.fl` had its `show` deleted and no import to take its place, so a `use`
is added where a file calls a prelude helper it does not define.
"""
import pathlib
import re
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent
PRELUDE = D / "examples" / "design" / "prelude.fl"
DRIVER = D / "target" / "debug" / "flintc"

DECL = re.compile(r"^fn\s+(\w+)\s*\(", re.M)


def defs(text):
    """name -> (start line, end line) for every function definition."""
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
            out[m.group(1)] = (i, j)
            i = j
            continue
        i += 1
    return out


def run(text, path):
    probe = path.with_name(".fold.fl")
    probe.write_text(text)
    r = subprocess.run(
        [str(DRIVER), str(probe), "--run"],
        capture_output=True,
        cwd=str(D),
        text=True,
        timeout=300,
        stdin=subprocess.DEVNULL,
    )
    probe.unlink(missing_ok=True)
    return r.returncode, r.stdout, r.stderr


def diagnostic(result):
    """A diagnostic is a program that does not run, and the driver writes it on
    standard output rather than standard error."""
    return result[1].strip().startswith("E_")


def main():
    want = set(defs(PRELUDE.read_text()))
    apply = "--apply" in sys.argv
    folded = added = 0

    for path in sorted(D.glob("examples/**/*.fl")):
        if path.name == "prelude.fl":
            continue
        text = path.read_text()
        if 'prelude.fl"' not in text:
            continue
        # the file as it stood before the prelude widened
        before_text = "\n".join(l for l in text.split("\n") if 'prelude.fl"' not in l)
        have = defs(before_text)
        own = sorted(n for n in want if n in have)
        if not own:
            continue
        lines = before_text.split("\n")
        for n in sorted(own, key=lambda n: -have[n][0]):
            start, end = have[n]
            lines[start:end] = []
        after_text = "\n".join(lines)
        before = run(before_text, path)
        after = run(after_text, path)
        if before != after and not diagnostic(before):
            print(f"  kept   {path.relative_to(D)}: {', '.join(own)} print other bytes")
            continue
        folded += len(own)
        if apply:
            path.write_text(after_text)
        print(
            f"  {'folded' if apply else 'would fold':<12} {len(own):>2} from "
            f"{path.relative_to(D)}: {', '.join(own)}"
        )

    for path in sorted(D.glob("examples/**/*.fl")):
        if path.name == "prelude.fl":
            continue
        text = path.read_text()
        if 'prelude.fl"' in text:
            continue
        have = set(defs(text))
        calls = [n for n in want if n not in have and re.search(rf"(?<!\w){n}\(", text)]
        if not calls:
            continue
        rel = path.relative_to(D / "examples").parent
        prefix = "../" if str(rel) != "." else ""
        lines = text.split("\n")
        at = 0
        while at < len(lines) and (
            lines[at].strip().startswith("//") or not lines[at].strip()
        ):
            at += 1
        lines.insert(at, f'use "{prefix}design/prelude.fl";')
        after_text = "\n".join(lines)
        before = run(text, path)
        after = run(after_text, path)
        if before != after and not diagnostic(before):
            print(f"  kept   {path.relative_to(D)}: the import changes the answer")
            continue
        added += 1
        if apply:
            path.write_text(after_text)
        print(f"  {'imported' if apply else 'would import':<12} {path.relative_to(D)}")

    print(f"\n{folded} definitions folded, {added} files given the import")
    if not apply:
        print("pass --apply to write")


if __name__ == "__main__":
    main()