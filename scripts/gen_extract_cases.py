"""Generate the port's case corpus from the TypeScript original's own tests.

The cases are the authority's, not ours. `tests/extract_test.ts` in phonescout
holds the titles its author wrote to pin the behaviour this port claims to
reproduce, and a case a person invents proves only that the two programs agree
about the case the person thought of.

The generator writes two files from one harvest: the Flint literals the port
reads, and the JSON the oracle reads. Both come from the same list, because a
diff gate that lets the two sides disagree about the corpus compares nothing.

A title is kept when it looks like a listing: it carries a digit, a space, and
more than a handful of characters. Test names, import paths, and the expected
values the original asserts are string literals too, and they are not cases.
"""
import json
import pathlib
import re

SRC = pathlib.Path.home() / "Projects/phonescout/tests/extract_test.ts"
FL = pathlib.Path(
    "/home/anas/Projects/freestanding-lang/examples/ported/extract_cases.fl"
)
JSON = pathlib.Path("/home/anas/Projects/freestanding-lang/examples/ported/extract_cases.json")


def looks_like_a_title(text: str) -> bool:
    """A listing title, and not a test name, an import path, or source code.

    The original's test file is TypeScript, so a harvest reads its syntax too:
    an assert, a call, and a property access all carry quotes. A title carries
    words and a number and no operator.
    """
    if len(text) < 8 or len(text) > 400:
        return False
    if " " not in text:
        return False
    if not re.search(r"\d", text):
        return False
    for marker in ("=>", ";", "==", "!=", ".specs", "Deno", "\\n", "assert"):
        if marker in text:
            return False
    if text.startswith(("./", "../", "@", "#", "(", ")", "[")):
        return False
    return True


def harvest():
    """Evaluate every run of string literals the original joins with `+`.

    A title is often written as a concatenation across lines, and a harvest that
    takes literals one at a time turns one case into two broken ones. Joining
    the runs first is the difference between the corpus the author wrote and a
    corpus that looks like it.
    """
    text = SRC.read_text()
    runs = re.findall(r'(?:"(?:[^"\\]|\\.)*"\s*\+\s*)+"(?:[^"\\]|\\.)*"'
                      r'|"(?:[^"\\]|\\.)*"', text)
    titles = []
    for run in runs:
        parts = re.findall(r'"((?:[^"\\]|\\.)*)"', run)
        titles.append("".join(parts).replace('\\"', '"'))
    seen, out = set(), []
    for title in titles:
        if title in seen or not looks_like_a_title(title):
            continue
        seen.add(title)
        out.append(title)
    return out


def flint_literal(text: str) -> str:
    body = text.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{body}"'


def main():
    titles = harvest()
    print(f"harvested {len(titles)} titles from {SRC.name}")

    lines = [
        "// The case corpus, generated from phonescout/tests/extract_test.ts by",
        "// scripts/gen-extract-cases.py. The TypeScript original's own tests are",
        "// the authority, so a case here is a case its author wrote to pin the",
        "// behaviour this port reproduces rather than one we thought of.",
        "",
        "let EXTRACT_CASES: [string] = [",
    ]
    for title in titles:
        lines.append(f"    {flint_literal(title)},")
    lines.append("];")
    FL.write_text("\n".join(lines) + "\n")
    JSON.write_text(json.dumps(titles, indent=2) + "\n")
    print(f"wrote {FL.name} and {JSON.name}")
    # The generated file is part of the corpus, so it is formatted the way the
    # corpus is: a generated file that is not canonical fails the same gate a
    # hand-written one does, and a generator that emits non-canonical text is a
    # generator that needs a format step after every run.
    print(f"  run: flintc --format {FL.name}")


if __name__ == "__main__":
    main()