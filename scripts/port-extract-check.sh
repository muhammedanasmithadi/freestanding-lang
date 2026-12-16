#!/usr/bin/env bash
# The extract port's bar: agree with the TypeScript original it ports, on the
# host and on a machine with no operating system.
#
#   PASS the port agrees with the original, and both machines agree
#   FAIL <field> disagrees, or one machine differs from the other
#
# The original is src/core/extract.ts in phonescout, run through
# extract_reference.mjs under bun. A case the two disagree on is a port that is
# wrong rather than a test that needs updating, so the oracle is run rather
# than stored: a stored answer proves the file still holds and not that the port
# is right.
#
# The port prints five lines per case -- the brand, the qualifiers, the model
# key, the clean model name, and the eighteen spec fields joined by tabs. The
# oracle prints the same shape, and the diff is byte for byte.
#
# Exits nonzero on any disagreement.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

ORACLE_DIR="$HOME/Projects/phonescout"
ORACLE="$ORACLE_DIR/extract_reference.mjs"
CASES="examples/ported/extract_cases.json"

step() {
    printf '\n== %s\n' "$1"
}

report() {
    if [ "$1" = "ok" ]; then
        printf 'PASS %s\n' "$2"
    else
        printf 'FAIL %s\n' "$2"
    fi
}

step "check 1: the runtime archive and the driver"
bash scripts/build-guest-archive.sh >/dev/null 2>"$WORK/rt.err" || {
    echo "the guest runtime archive did not build"
    sed 's/^/     /' "$WORK/rt.err"
    exit 1
}
cargo build -q -p flintc 2>"$WORK/build.err" || {
    echo "the driver did not build"
    sed 's/^/     /' "$WORK/build.err"
    exit 1
}
report ok "the driver and the guest archive build"

step "check 2: the original answers on the machine that owns it"
if ! command -v bun >/dev/null 2>&1; then
    # This suite's code for "this machine cannot run it" is two, the same code
    # `port-args` and `port-normalize` answer for the same condition. A gate
    # that calls an absent runtime a failure reports a broken port on a machine
    # that never ran the original, and a runner cannot tell that from a port
    # that genuinely disagrees.
    echo "Skipped, because bun is not on the path and the oracle cannot run"
    exit 2
fi
if [ ! -f "$ORACLE" ]; then
    echo "FAIL $ORACLE is not there"
    exit 1
fi
if [ ! -f "$CASES" ]; then
    echo "FAIL $CASES is not there, and the oracle has no cases to answer"
    exit 1
fi
(cd "$ORACLE_DIR" && bun "$ORACLE") >"$WORK/oracle" 2>"$WORK/oracle.err" || {
    echo "FAIL the oracle did not run"
    sed 's/^/     /' "$WORK/oracle.err" | head -6
    exit 1
}
cases=$(wc -l <"$WORK/oracle")
report ok "the original answers $cases cases"

step "check 3: the port answers on the host, in the same shape"
"./target/debug/flintc" examples/ported/extract.fl --run >"$WORK/host" 2>&1
host_status=$?
if [ "$host_status" != 0 ]; then
    report bad "the port exits $host_status on the host"
    sed 's/^/     /' "$WORK/host" | head -8
    exit 1
fi
# The oracle prints one line per case and the port prints five, so the port's
# spec line is the fifth of each group.
python3 - "$WORK/oracle" "$WORK/host" "$WORK/specs" <<'PY' || exit 1
import sys
oracle_lines = open(sys.argv[1]).read().rstrip("\n").split("\n")
host_lines = [l for l in open(sys.argv[2]).read().split("\n")]
# drop the trailing empty line a final newline leaves
while host_lines and host_lines[-1] == "":
    host_lines.pop()
spec = [host_lines[i] for i in range(4, len(host_lines), 5)]
if len(spec) != len(oracle_lines):
    print(f"FAIL the port prints {len(spec)} spec lines and the oracle answers {len(oracle_lines)}")
    raise SystemExit(1)
open(sys.argv[3], "w").write("\n".join(spec) + "\n")
PY
report ok "the port prints one spec line per case"

step "check 3b: the four string fields agree with the original, and not only the spec row"
# The oracle prints four string fields and then the eighteen spec fields. The
# port prints the four on their own lines and the eighteen joined. Comparing
# only the eighteen meant the four string fields were never compared at all,
# and a brand that was wrong on five of the twenty-nine cases still reported
# "every field agrees with the original".
python3 - "$WORK/oracle" "$WORK/host" <<'PY' || exit 1
import sys
oracle_lines = open(sys.argv[1]).read().rstrip("\n").split("\n")
host_lines = [l for l in open(sys.argv[2]).read().split("\n")]
while host_lines and host_lines[-1] == "":
    host_lines.pop()
NAMES = ["brand", "qualifiers", "model key", "clean model name"]
bad = 0
for index, want_row in enumerate(oracle_lines, start=1):
    at = (index - 1) * 5
    want = want_row.split("\t")[:4]
    have = host_lines[at:at + 4]
    if len(have) != 4:
        print(f"FAIL {index}: four string fields wanted, {len(have)} answered")
        bad += 1
        continue
    for name, w, h in zip(NAMES, want, have):
        if w != h:
            print(f"FAIL {index}: {name} -- the original says {w!r}, the port says {h!r}")
            bad += 1
if bad:
    raise SystemExit(1)
print(f"all {len(oracle_lines)} cases agree on the four string fields")
PY
report ok "the four string fields agree with the original on every case"

step "check 4: the port agrees with the original, field by field"
python3 - "$WORK/oracle" "$WORK/specs" <<'PY'
import sys

FIELDS = [
    "ram", "storage", "mah", "watt", "inch", "hz", "mp", "uw", "tele",
    "aperture", "5g", "ip", "nfc", "ois", "panel", "resolution",
    "colour", "antutu",
]
oracle = open(sys.argv[1]).read().rstrip("\n").split("\n")
spec = open(sys.argv[2]).read().rstrip("\n").split("\n")
bad = 0
for index, (want_row, have_row) in enumerate(zip(oracle, spec), start=1):
    # The oracle prints the four string fields and then the eighteen spec
    # fields; the port prints the four on their own lines and the eighteen
    # joined. The comparison is the eighteen.
    want = want_row.split("\t")[4:]
    have = have_row.split("\t")
    if len(have) != len(want):
        print(f"FAIL {index}: {len(want)} fields wanted, {len(have)} answered")
        bad += 1
        continue
    for name, w, h in zip(FIELDS, want, have):
        if w != h:
            print(f"FAIL {index}: {name} -- the original says {w!r}, the port says {h!r}")
            bad += 1
print(f"\n{len(oracle) - bad if not bad else len(oracle)} cases, {bad} disagreements")
raise SystemExit(1 if bad else 0)
PY
if [ $? != 0 ]; then
    report bad "a field disagrees"
    exit 1
fi
report ok "every field agrees with the original"

step "check 5: the port answers on the machine with no OS"
IMAGE="$WORK/extract.elf"
"./target/debug/flintc" --emit examples/ported/extract.fl -o "$WORK/extract.s" 2>"$WORK/emit.err" || {
    report bad "the port does not lower"
    sed 's/^/     /' "$WORK/emit.err" | head -6
    exit 1
}
as --64 "$WORK/extract.s" -o "$WORK/extract.o" 2>"$WORK/as.err" || {
    report bad "the port does not assemble"
    sed 's/^/     /' "$WORK/as.err" | head -6
    exit 1
}
ld -e _start --static -o "$IMAGE" "$WORK/extract.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err" || {
    report bad "the port does not link"
    sed 's/^/     /' "$WORK/ld.err" | head -6
    exit 1
}
"./target/debug/flint-kvm" "$IMAGE" >"$WORK/guest" 2>"$WORK/guest.err"
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the guest exits $guest_status"
    sed 's/^/     /' "$WORK/guest.err" | head -6
    exit 1
fi
if ! cmp -s "$WORK/host" "$WORK/guest"; then
    report bad "the guest prints different bytes than the host"
    diff -u "$WORK/host" "$WORK/guest" | sed 's/^/     /' | head -20
    exit 1
fi
report ok "the guest prints the same bytes as the host"

step "check 6: the port is covered by the workspace suite"
if cargo test --workspace --quiet >"$WORK/test.log" 2>&1; then
    report ok "the workspace tests pass with the port in place"
else
    report bad "the workspace tests fail with the port in place"
    sed 's/^/     /' "$WORK/test.log" | head -12
    exit 1
fi

printf '\n== summary\n'
echo "PASS $cases cases agree on the host and on the guest"
echo "all checks pass"