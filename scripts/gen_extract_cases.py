"""Generate the port's case corpus and word sets from the TypeScript original.

The cases are the authority's, not ours. `tests/extract_test.ts` in phonescout
holds the titles its author wrote to pin the behaviour this port claims to
reproduce, and a case a person invents proves only that the two programs agree
about the case the person thought of.

The two word sets are read out of `src/core/extract.ts` for the same reason: a
colour word is what makes a model key stop early, and the stop words are what it
drops once it has two tokens. Both are data rather than logic, and a set typed by
hand in a port is a set that drifts from the program it ports.

The generator writes two files from one harvest: the Flint literals the port
reads, and the JSON the oracle reads. Both come from the same list, because a
diff gate that lets the two sides disagree about the corpus compares nothing.

A title is kept when it looks like a listing: it carries a digit, a space, and
more than a handful of characters. Test names, import paths, and the expected
values the original asserts are string literals too, and they are not cases. A
run of literals the original joins with `+` is joined here too, because a harvest
that takes literals one at a time turns one title into two broken ones.
"""
import json
import pathlib
import re

# The repository this script belongs to, found from the script's own place, and
# the two files it writes inside it. A hard-coded output path meant that running
# the generator from a copy of the repository rewrote the copy's neighbour.
D = pathlib.Path(__file__).resolve().parent.parent

SRC = pathlib.Path.home() / "Projects/phonescout/src/core/extract.ts"
TESTS = pathlib.Path.home() / "Projects/phonescout/tests/extract_test.ts"
FL = D / "examples" / "ported" / "extract_cases.fl"
JSON = D / "examples" / "ported" / "extract_cases.json"


def looks_like_a_title(text: str) -> bool:
    """A listing title, and not a test name, an import path, or source code.

    The original's test file is TypeScript, so a harvest reads its syntax too: an
    assert, a call, and a property access all carry quotes. A title carries words
    and a number and no operator.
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


def harvest_cases():
    text = TESTS.read_text()
    runs = re.findall(
        r'(?:"(?:[^"\\]|\\.)*"\s*\+\s*)+"(?:[^"\\]|\\.)*"' r'|"(?:[^"\\]|\\.)*"',
        text,
    )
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


def harvest_words():
    text = SRC.read_text()
    colour_block = re.search(r"const COLOUR_WORDS = new Set\(\[(.*?)\]\)", text, re.S)
    stop_block = re.search(r"const stop = new Set\(\[(.*?)\]\)", text, re.S)
    if not (colour_block and stop_block):
        raise SystemExit(
            "the original no longer spells its two word sets the way it did"
        )
    return (
        re.findall(r'"([^"]*)"', colour_block.group(1)),
        re.findall(r'"([^"]*)"', stop_block.group(1)),
    )


def flint_literal(text: str) -> str:
    body = text.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{body}"'


def block(words) -> str:
    return "[" + ", ".join(flint_literal(w) for w in words) + "]"


def main():
    titles = harvest_cases()
    colour, stop = harvest_words()
    print(f"harvested {len(titles)} titles, {len(colour)} colour words, {len(stop)} stop words")

    lines = [
        "// The case corpus and the two word sets, generated from",
        "// phonescout/src/core/extract.ts and phonescout/tests/extract_test.ts by",
        "// scripts/gen-extract-cases.py. The TypeScript original is the authority,",
        "// so no case here and no word here is typed by a person.",
        "",
        "// The colour words. One stops a model key early, and the rescued model",
        "// tag rides ahead of them, which is why this set and that rule meet.",
        f"let COLOUR_WORDS: [string] = {block(colour)};",
        "",
        "// The stop words. A key keeps them before its second token and drops them",
        "// after it, so the same word is kept or dropped by position.",
        f"let STOP_WORDS: [string] = {block(stop)};",
        "",
        "let EXTRACT_CASES: [string] = [",
    ]
    for title in titles:
        lines.append(f"    {flint_literal(title)},")
    lines.append("];")
    FL.write_text("\n".join(lines) + "\n")
    JSON.write_text(json.dumps(titles, indent=2) + "\n")
    print(f"wrote {FL.name} and {JSON.name}")
    print("  run: flintc --format examples/ported/extract_cases.fl")


if __name__ == "__main__":
    main()