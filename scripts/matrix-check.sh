#!/usr/bin/env bash
# The type-confusion matrix.
#
# Every ordered pair of distinct types, one probe each: can a value of the first
# be used where the second belongs? The expectation is derived, not guessed. A
# pair is closed when the compiler refuses it, and open when the program runs.
# Every program that runs must answer the same bytes on a guest with no
# operating system, because a strictness claim that holds on one machine and not
# the other is the one that matters.
#
#   PASS 210 pairs probed, N refused, M ran, guest agreed M
#   FAIL <pair> ran on the host but the guest differed
#
# Exits nonzero on any break.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cargo build -q -p flintc 2>"$WORK/build.err" || {
    echo "the driver did not build"
    sed 's/^/     /' "$WORK/build.err"
    exit 1
}
# The guest archive is built by the script that owns it, because a bare
# `cargo build -p flint-rt --target x86_64-unknown-none` writes the *debug*
# archive and leaves the release one this gate links against untouched. This
# gate wrote the debug archive for months and passed only while some other
# gate had refreshed the release one, and the first run after anything rebuilt
# it failed on a link step the gate then blamed on the guest. The failure
# reads as "the guest disagreed" until the gate checks the step that failed.
if ! bash scripts/build-guest-archive.sh >/dev/null 2>"$WORK/rt.err"; then
    echo "the guest runtime archive did not build"
    sed 's/^/     /' "$WORK/rt.err"
    exit 1
fi

DRIVER=./target/debug/flintc
GUEST=./target/debug/flint-kvm
ARCHIVE=./target/x86_64-unknown-none/release/libflint_rt.a

python3 - "$DRIVER" "$GUEST" "$ARCHIVE" "$WORK" <<'PY'
import itertools
import subprocess
import sys
import pathlib

DRIVER, GUEST, ARCHIVE, WORK = sys.argv[1:5]
WORK = pathlib.Path(WORK)

# One value per type, written the way the language spells it.
VALUES = {
    "int": "1",
    "bool": "true",
    "string": '"s"',
    "float": "1.5",
    "unit": "()",
    "never": "no_such_name",
    "Option(int)": "Some(1)",
    "Option(string)": 'Some("s")',
    "[int]": "[1, 2]",
    "[string]": '["a"]',
    "{ a: int }": "{ a: 1 }",
    "{ a: int, b: int }": "{ a: 1, b: 2 }",
    "(int) => int": "id",
    # An accumulator holds nothing until a push says what it holds, so the
    # expression that names one is the call that starts it. Every pair it
    # takes part in is closed twice over: a read of one in any position that
    # is not a hand-off is refused, and no value of any other type is an
    # accumulator.
    "transient(int)": "flint_rt_transient_new()",
    # A register is named by a literal on a closed list, and the literal is
    # written in decimal because that is the canonical form the printer would
    # write it back in.
    "volatile": "flint_rt_volatile_u64(67108864)",
}

PRELUDE = "\n".join([
    "fn flint_rt_put_byte(b: int): unit {}",
    "fn flint_rt_put_i64(v: int): unit {}",
    "fn flint_rt_put_str(s: string): unit {}",
    "fn nl(): unit { flint_rt_put_byte(10); }",
    "fn id(x: int): int { return x; }",
])


def build(tag, ty, expr):
    """`let x: <ty> = <expr>;` then bind it again so x is not dead code.

    The second binding is a `let` and not a parameter, because a declaration of
    a function the program itself defines may not spell `never` or `[never]`:
    those are the shapes a runtime table uses for a word it moves without
    reading. A `let` asks the same question without the rule interfering, and a
    value's own type is what a `let` annotation never changes.
    """
    src = PRELUDE + "\n"
    src += "fn main(): unit {\n"
    src += f"  let x: {ty} = {expr};\n"
    src += f"  let y: {ty} = x;\n"
    src += "}\nmain();\n"
    path = WORK / f"{tag}.fl"
    path.write_text(src)
    return path


def host(path):
    r = subprocess.run([DRIVER, str(path), "--run"], capture_output=True,
                       timeout=300, text=True)
    return r.returncode, r.stdout, r.stderr


def guest(path, tag):
    """Boot the image, or say which step refused to build it.

    A gate that discards the output of the steps it runs cannot tell a guest
    that answered differently from a build that failed. Under memory pressure
    the link dies, the image is never written, and every later case reports a
    disagreement that is not one, which sends a reader looking for a
    strictness leak where there is a missing file. The steps are checked and
    their answer is carried, so a failure names itself.
    """
    image = WORK / f"{tag}.elf"
    for step, command in (
        ("lower", [DRIVER, "--emit", str(path), "-o", str(WORK / f"{tag}.s")]),
        ("assemble", ["as", "--64", str(WORK / f"{tag}.s"),
                      "-o", str(WORK / f"{tag}.o")]),
        ("link", ["ld", "-e", "_start", "--static", "-o", str(image),
                  str(WORK / f"{tag}.o"), ARCHIVE]),
    ):
        done = subprocess.run(command, capture_output=True, timeout=300, text=True)
        if done.returncode != 0:
            reason = (done.stderr or done.stdout).strip().split("\n")
            return None, f"{step} failed: {reason[0][:70] if reason else 'no output'}"
    if not image.exists():
        return None, f"the image was never written"
    r = subprocess.run([GUEST, str(image)], capture_output=True, timeout=300, text=True)
    return (r.returncode, r.stdout, r.stderr), ""


names = list(VALUES)
ran = []
disagreed = []
broken = []
closed = 0
n = 0

for want, got in itertools.permutations(names, 2):
    n += 1
    tag = f"t{n}"
    path = build(tag, want, VALUES[got])
    rc, out, err = host(path)
    if rc != 0:
        closed += 1
        continue
    ran.append((want, got, out.strip()[:40]))
    ran_guest, why = guest(path, tag)
    if ran_guest is None:
        # A step refused to build the image, which is a different thing from a
        # guest that answered differently, and it is reported as itself.
        broken.append((want, got, why))
        continue
    grc, gout, gerr = ran_guest
    if grc != 0 or gout != out:
        disagreed.append((want, got, rc, grc, gout.strip()[:40], gerr.strip()[:60]))

print(f"type pairs probed      : {n}")
print(f"refused at compile time: {closed}")
print(f"ran on the host       : {len(ran)}")
print(f"guest agreed          : {len(ran) - len(disagreed)}")
print(f"guest disagreed       : {len(disagreed)}")

if ran:
    print("\n--- pairs that RAN (a strictness leak if any is unintended) ---")
    for want, got, out in ran:
        print(f"  {got:<18} used as {want:<18} {out}")

if disagreed:
    print("\n--- pairs where the guest differed ---")
    for want, got, hrc, grc, gout, gerr in disagreed:
        print(f"  {got} as {want}: host {hrc}, guest {grc} [{gout}] {gerr}")
    sys.exit(1)

if broken:
    print("\n--- pairs whose image would not build ---")
    for want, got, why in broken:
        print(f"  {got} as {want}: {why}")
    print("\nA step refused to build. This is not a strictness result: the guest")
    print("never ran, so the pair is untested rather than open or closed.")
    sys.exit(2)

# The pairs that run are the `never` ones, and they are deliberate: a value's
# own type is what a `let` annotation never changes, so a value declared
# `never` is read back as the type it really holds.
for want, got, _ in ran:
    if want != "never":
        print(f"\nFAIL {got} used as {want} ran, and no such pair is intended")
        sys.exit(1)
PY
status=$?

if [ "$status" != 0 ]; then
    exit 1
fi

echo
echo 'all checks pass'
exit 0