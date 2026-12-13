"""Generate the Flint side of the soc table from the TypeScript original.

The TypeScript is the authority, so the numbers in the Flint data come from it
rather than from a person reading it. A table typed by hand drifts, and a port
that drifts is worse than no port: it agrees with itself and disagrees with the
program it claims to port.
"""
import re
import pathlib

# The repository this script belongs to, found from the script's own place, and
# the table it writes inside it. A hard-coded output path meant that running
# the generator from a copy of the repository rewrote the copy's neighbour.
D = pathlib.Path(__file__).resolve().parent.parent

SRC = pathlib.Path.home() / "Projects/phonescout/src/knowledge/soc.ts"
OUT = D / "examples" / "ported" / "socs.fl"

text = SRC.read_text()

# One entry per `name:`, taking the fields this port needs in the order they
# appear, so the table shape is read from the original rather than assumed.
entries = []
for block in re.finditer(r'\{\s*name:\s*"([^"]+)"(.*?)\n  \}', text, re.S):
    name, rest = block.group(1), block.group(2)
    antutu = re.search(r'antutu:\s*(\d+)', rest)
    aliases = re.search(r'aliases:\s*\[([^\]]*)\]', rest)
    if not (antutu and aliases):
        continue
    words = re.findall(r'"([^"]*)"', aliases.group(1))
    entries.append((name, int(antutu.group(1)), words))

print(f"read {len(entries)} chips from the original")

lines = [
    "// The chip table, generated from src/knowledge/soc.ts by",
    "// scripts/gen-soc.py. The TypeScript is the authority, so no number here is",
    "// typed by a person.",
    "",
    "type Chip = { name: string, antutu: int, aliases: [string] };",
    "",
    "fn chip(name: string, antutu: int, aliases: [string]): Chip {",
    "    return { name: name, antutu: antutu, aliases: aliases };",
    "}",
    "",
    "// One entry per chip, in the order the original declares them. The alias",
    "// index sorts by length, and the port keeps the original order for equal",
    "// lengths, which is what the original's stable sort does.",
    "",
    "fn chips(): [Chip] {",
    "    return [",
]

for name, antutu, aliases in entries:
    words = ", ".join(f'"{a}"' for a in aliases)
    lines.append(f'        chip("{name}", {antutu}, [{words}]),')

lines += [
    "    ];",
    "}",
    "",
]
OUT.write_text("\n".join(lines) + "\n")
print(f"wrote {OUT} with {len(entries)} chips and "
      f"{sum(len(a) for _, _, a in entries)} aliases")