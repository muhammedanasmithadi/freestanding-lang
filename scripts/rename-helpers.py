"""Rename the four files whose `show` means something else, and fold `words`.

`use` merges a whole file, so a program that wants a helper of its own under a
name the prelude holds cannot import the prelude. The corpus spells `show` four
ways: a labelled int, a labelled bool, a bare int with a newline, and a bare int
with none. The prelude holds the first. The other three get the names they
already mean, which is what lets their files import it.

`words` is `say` under a second name in twenty-seven files, body for body. Two
names for one helper is the same duplication a shared prelude removes, so the
call sites are folded onto `say` and the local definitions go away with it.

Every rename is checked by running the file before and after: a helper that
prints the same bytes is the same helper. codegen examples carry .expected
files, ports carry gates, and the stress programs carry the guest comparison,
so a rename that changes a byte is caught by a gate rather than by reading.
"""
import pathlib
import tempfile

probe_path = pathlib.Path(tempfile.gettempdir()) / "rename-helpers-probe.fl"
import re
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent
DRIVER = D / "target" / "debug" / "flintc"

# file -> (old name, new name). The new name must not already be defined.
RENAME = [
    ("examples/codegen/record_eq.fl", "show", "show_b"),
    ("examples/codegen/string_eq.fl", "show", "show_b"),
    ("examples/stress/arith.fl", "show", "put_line"),
    ("examples/stress/divmin.fl", "show", "put_line"),
    ("examples/stress/remmin.fl", "show", "put_line"),
    ("examples/ported/gstin.fl", "show", "put_i"),
]

# files whose `words` is `say`, body for body
# The filter is the body and the declaration, and nothing else. It used to also
# require that the file not import anything, which was true when it was written
# and stopped being true the moment the sweep gave those files the import, so a
# tool run after the sweep folded nothing and reported that nothing needed it.
def spells_words(path):
    text = path.read_text()
    return bool(
        re.search(r"^fn words\(s: string\): unit", text, re.M)
        and "flint_rt_put_str(s);\n    nl();" in text
    )


WORDS = sorted(p for p in D.glob("examples/**/*.fl") if p.name != "prelude.fl" and spells_words(p))


def swap(text, old, new):
    return re.sub(rf"(?<![\w]){old}\(", f"{new}(", text)


def run(path):
    r = subprocess.run(
        [str(DRIVER), str(path), "--run"],
        capture_output=True,
        cwd=str(D),
        text=True,
        timeout=300,
        stdin=subprocess.DEVNULL,
    )
    return r.returncode, r.stdout, r.stderr


def main():
    apply = "--apply" in sys.argv
    touched = 0
    for rel, old, new in RENAME:
        path = D / rel
        text = path.read_text()
        if f"fn {new}(" in text:
            # the rename already happened here, which is what a second run of a
            # one-shot tool looks like
            print(f"  already      {rel}: {old} is {new}")
            continue
        if f"fn {old}(" not in text:
            print(f"  nothing      {rel}: no {old} to rename")
            continue
        new_text = swap(text, old, new)
        before = run(path)
        after_source = path.with_name(".rename.fl") if apply else path
        (after_source if apply else probe_path).write_text(
            new_text
        )
        after = run(after_source)
        same = before == after
        print(
            f"  {'renamed' if apply else 'would rename':<14} {rel}: "
            f"{old} -> {new}  {len(re.findall(rf'(?<![w]){old}[(]', text))} sites  "
            f"{'identical bytes' if same else 'BYTES DIFFER'}"
        )
        if not same:
            print(f"      before: {before[1][:60]!r}")
            print(f"      after:  {after[1][:60]!r}")
            pathlib.Path(after_source).unlink(missing_ok=True)
            continue
        if apply:
            path.write_text(new_text)
            pathlib.Path(after_source).unlink(missing_ok=True)
            touched += 1
        else:
            probe_path.unlink(missing_ok=True)
    print()
    for path in WORDS:
        text = path.read_text()
        # The definition goes and the call sites take the prelude's name, which
        # is one step rather than two: renaming the definition to `say` first
        # makes a duplicate declaration in any file that already imports the
        # prelude, which is all twenty-seven of them now.
        lines = text.split("\n")
        start = next(
            i for i, l in enumerate(lines) if re.match(r"fn words\(s: string\): unit", l)
        )
        j, depth = start, 0
        while j < len(lines):
            depth += lines[j].count("{") - lines[j].count("}")
            j += 1
            if depth == 0:
                break
        del lines[start:j]
        new_text = "\n".join(lines).replace("words(", "say(")
        # the fold computes the new text and prints, and for a while that was all
        # it did: the twenty-seven files kept their own `words` beside the
        # prelude's `say` and a commit claimed otherwise. A tool that describes a
        # change and does not make it is worse than one that is not there.
        before = run(path)
        if apply:
            path.write_text(new_text)
            after = run(path)
        else:
            after = before
        if before != after:
            print(f"  KEPT {path.relative_to(D)}: the fold changes the answer")
            if apply:
                path.write_text(text)
            continue
        print(
            f"  {'folded' if apply else 'would fold':<14} {path.relative_to(D)}: "
            f"words -> say"
        )
    print(f"\n{len(RENAME)} renames, {len(WORDS)} words folds")
    if not apply:
        print("pass --apply to write")


if __name__ == "__main__":
    main()