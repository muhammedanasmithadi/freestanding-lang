#!/usr/bin/env python3
"""The frame bound, proven over the whole corpus.

The frame allocator has lost a word more times in this project than any other
component: `need_*` counts the scratch a nested expression needs, one walk
emits the code, and a word counted once and emitted twice — or counted never
— lands a store on memory the allocator does not own. The instance this gate
exists for: `Assert` evaluated its condition one depth up without charging the
word, so `examples/stress/assertfail.fl` emitted `movq %rax, -8(%rsp)` under a
`subq $24, %rsp`. Nothing downstream noticed, because the byte landed in the
red zone and the very next instruction read it back.

The check is deliberately syntactic and total. Every program in the corpus is
lowered, and for every function the gate proves, from the emitted text alone,
that every `(%rsp)` operand names a word inside the frame the prologue
allocated. It does not run the programs and it does not trust the allocator;
it reads the two facts the bug corrupts and requires them to agree.

`examples/stress/checker.fl` is the one corpus program that is refused by the
checker by design, so it has no image to read; it is skipped.

Exit codes
  0  every stack-relative operand in every lowered corpus program is in frame
  1  one is not, or a corpus program did not lower
"""
import re
import subprocess
import sys
import pathlib
import tempfile

D = pathlib.Path(__file__).resolve().parent.parent
CORPUS = sorted(D.glob("examples/**/*.fl"))
REFUSED = {"examples/stress/checker.fl"}
DRIVER = D / "target" / "debug" / "flintc"

FUNC = re.compile(r"^([A-Za-z_][A-Za-z0-9_.]*):$")
SUBQ = re.compile(r"^\s+subq\s+\$(\d+),\s*%rsp\s*$")
RSP_REF = re.compile(r"(-?\d+)?\(\s*%rsp\s*\)")

fails = []
frames_seen = 0
refs_seen = 0
loaded = 0

with tempfile.TemporaryDirectory(prefix="frame-bounds-") as tmp:
    for src in CORPUS:
        rel = src.relative_to(D)
        if str(rel) in REFUSED:
            continue
        out = pathlib.Path(tmp) / (src.stem + ".s")
        proc = subprocess.run(
            [str(DRIVER), str(src), "--emit", "-o", str(out)],
            capture_output=True, text=True, cwd=str(D), timeout=300,
        )
        if proc.returncode != 0:
            detail = (proc.stderr or proc.stdout).strip().splitlines()
            fails.append((rel, "the program did not lower", detail[:1]))
            continue
        loaded += 1
        current = None
        frame = None
        for line in out.read_text().splitlines():
            header = FUNC.match(line)
            if header:
                current = header.group(1)
                frame = None
                continue
            if current is None:
                continue
            m = SUBQ.match(line)
            if m and frame is None:
                frame = int(m.group(1))
                frames_seen += 1
                continue
            for off in RSP_REF.findall(line):
                refs_seen += 1
                at = int(off) if off else 0
                if frame is None:
                    fails.append((rel, current, f"(%rsp) operand with no frame prologue: {line.strip()}"))
                elif at < 0 or at >= frame:
                    fails.append((rel, current, f"offset {at} outside frame of {frame}: {line.strip()}"))

print(f"corpus: {loaded} programs lowered, {frames_seen} frames, {refs_seen} stack references checked")
for name, where, detail in fails:
    print(f"FAIL {name}: {where}: {detail}")
print(f"{loaded - len({f[0] for f in fails})}/{loaded} programs clean")
raise SystemExit(1 if fails else 0)
