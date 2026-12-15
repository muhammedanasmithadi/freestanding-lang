#!/usr/bin/env python3
"""The repository root holds only what the repository says it holds.

A file in the root that git does not track is either a mistake or pollution
from something that ran with this directory as its working directory. The
second kind is not rare on a machine with a desktop app that renders things:
this repository has had ImageMagick PostScript documents appear in its root,
named after Python modules, because something wrote them where the shell
happened to be.

The gate fails on those files rather than removing them. A file the gate
deletes is a file nobody looked at, and the next one would arrive the same
way.

Every tracked file in the root is listed below, so the gate also says when
the root gains a file on purpose: the list is the claim, and a file that is
not on it is a claim nobody made.

Exit codes
  0  the root holds only tracked files
  1  an untracked file is in the root
"""
import pathlib
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent

# The tracked files in the repository root, as `git ls-files` reports them.
# Directories are not files: `crates/`, `docs/`, `examples/`, and `scripts/`
# are tracked trees, and `target/` is ignored.
root_files = set()
for line in subprocess.run(
    ["git", "ls-files"], capture_output=True, text=True, cwd=str(D),
    check=True,
).stdout.splitlines():
    if "/" not in line:
        root_files.add(line)

# The files that are in the root and are not tracked. `git status` reports
# them one per line, with a two-character status prefix and, for a rename, an
# arrow between the old and the new path.
untracked = []
for line in subprocess.run(
    ["git", "status", "--porcelain", "--untracked-files=all"],
    capture_output=True, text=True, cwd=str(D), check=True,
).stdout.splitlines():
    if not line.startswith("?? "):
        continue
    path = line[3:].strip()
    if "/" in path:
        continue
    untracked.append(path)

print(f"root files tracked by git: {len(root_files)}")
for name in sorted(root_files):
    print(f"  {name}")
print()

if untracked:
    print(f"FAIL {len(untracked)} untracked file(s) in the repository root:")
    for name in sorted(untracked):
        print(f"     {name}")
    print()
    print("A file in the root that git does not track is either a mistake or")
    print("pollution from something that ran here. Remove it, or say why it")
    print("belongs: a file on purpose goes into the tracked list above.")
    sys.exit(1)

print("PASS the repository root holds only tracked files")
print("all checks pass")
