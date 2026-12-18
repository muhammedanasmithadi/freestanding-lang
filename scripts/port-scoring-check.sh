#!/usr/bin/env bash
# The scoring port's bar: agree with the TypeScript original it ports, on the
# host and on a machine with no operating system.
#
#   PASS <n> cases agree byte for byte
#   FAIL <case> disagrees, or one machine differs from the other
#
# The originals are src/core/scoring/curves.ts and src/core/scoring/blend.ts in
# phonescout, run through scoring_reference.ts under bun. A case the two disagree
# on is a port that is wrong rather than a test that needs updating, so the
# oracle is run rather than stored.
#
# The port is split across two files: curves.fl covers the piecewise-linear
# score curves, and blend.fl covers the rating, confidence, deal, and total
# blends. Their outputs are concatenated and compared against the oracle, one
# line per case.
#
# Exits nonzero on any mismatch.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

failures=0

step() { printf '\n== %s\n' "$1"; }

report() {
    if [ "$1" = ok ]; then
        printf 'PASS %s\n' "$2"
    else
        printf 'FAIL %s\n' "$2"
        failures=$((failures + 1))
    fi
}

# The originals live in this project's scripts directory, so the oracle is found
# by name relative to the gate itself.
ORIGINAL=""
for candidate in \
    "scripts/scoring_reference.ts" \
    "scripts/scoring_reference.mjs"; do
    if [ -f "$candidate" ]; then
        ORIGINAL="$candidate"
        break
    fi
done

step "check 1: the oracle and the port are both present"
if [ -z "$ORIGINAL" ]; then
    report bad "no oracle was found beside or under the home directory"
    printf '\nThe gate needs the TypeScript original to answer against.\n'
    exit 2
fi
report ok "the oracle is at $ORIGINAL"

if [ ! -f examples/ported/curves.fl ]; then
    report bad "the port examples/ported/curves.fl is absent"
    exit 2
fi
report ok "the curve port is at examples/ported/curves.fl"

if [ ! -f examples/ported/blend.fl ]; then
    report bad "the port examples/ported/blend.fl is absent"
    exit 2
fi
report ok "the blend port is at examples/ported/blend.fl"

step "check 2: build the driver"
if cargo build -q -p flintc 2>"$WORK/driver.err"; then
    report ok "the driver builds"
else
    report bad "the build failed"
    sed 's/^/     /' "$WORK/driver.err"
    printf '\nThe driver did not build, so nothing can be compared.\n'
    exit 1
fi

step "check 3: the original answers on the reference machine"
if command -v bun >/dev/null 2>&1; then
    (cd "$(dirname "$ORIGINAL")" && bun "$(basename "$ORIGINAL")") >"$WORK/ts.out" 2>"$WORK/ts.err"
    status=$?
    if [ "$status" = 0 ] && [ -s "$WORK/ts.out" ]; then
        report ok "the original answered $(wc -l <"$WORK/ts.out") lines"
    else
        report bad "the original exited $status"
        sed 's/^/     /' "$WORK/ts.err" | head -8
        printf '\nThe oracle did not answer, so there is nothing to compare.\n'
        exit 1
    fi
else
    report bad "bun is not on PATH, and the oracle needs it"
    exit 2
fi

step "check 4: the ports answer on the host"
./target/debug/flintc examples/ported/curves.fl --run >"$WORK/curves.out" 2>"$WORK/curves.err" </dev/null
status=$?
if [ "$status" != 0 ]; then
    report bad "the curve port exits $status on the host"
    sed 's/^/     /' "$WORK/curves.err" | head -8
    exit 1
fi
report ok "the curve port answered $(wc -l <"$WORK/curves.out") lines"

./target/debug/flintc examples/ported/blend.fl --run >"$WORK/blend.out" 2>"$WORK/blend.err" </dev/null
status=$?
if [ "$status" != 0 ]; then
    report bad "the blend port exits $status on the host"
    sed 's/^/     /' "$WORK/blend.err" | head -8
    exit 1
fi
report ok "the blend port answered $(wc -l <"$WORK/blend.out") lines"

cat "$WORK/curves.out" "$WORK/blend.out" >"$WORK/flint.out"
# Flint prints `none` for an absent option; the original prints `null`.
# Normalize both to the same spelling before comparing.
sed 's/null/none/g' "$WORK/ts.out" >"$WORK/ts.norm"
sed 's/null/none/g' "$WORK/flint.out" >"$WORK/flint.norm"
if cmp -s "$WORK/ts.norm" "$WORK/flint.norm"; then
    report ok "$(wc -l <"$WORK/flint.out") lines agree byte for byte"
else
    report bad "the port prints different bytes than the original"
    diff -u "$WORK/ts.norm" "$WORK/flint.norm" | sed 's/^/     /' | head -20
fi

step "check 4b: the ports print the same bytes on the machine with no OS"
./target/debug/flintc examples/ported/curves.fl --emit -o "$WORK/curves.s" 2>"$WORK/curves_emit.err" || {
    report bad "the curve port does not lower"
    sed 's/^/     /' "$WORK/curves_emit.err" | head -6
    exit 1
}
as --64 "$WORK/curves.s" -o "$WORK/curves.o" 2>"$WORK/curves_as.err" || {
    report bad "the curve port does not assemble"
    sed 's/^/     /' "$WORK/curves_as.err" | head -6
    exit 1
}
ld -e _start --static -o "$WORK/curves.elf" "$WORK/curves.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/curves_ld.err" || {
    report bad "the curve port does not link"
    sed 's/^/     /' "$WORK/curves_ld.err" | head -6
    exit 1
}
./target/debug/flintc examples/ported/blend.fl --emit -o "$WORK/blend.s" 2>"$WORK/blend_emit.err" || {
    report bad "the blend port does not lower"
    sed 's/^/     /' "$WORK/blend_emit.err" | head -6
    exit 1
}
as --64 "$WORK/blend.s" -o "$WORK/blend.o" 2>"$WORK/blend_as.err" || {
    report bad "the blend port does not assemble"
    sed 's/^/     /' "$WORK/blend_as.err" | head -6
    exit 1
}
ld -e _start --static -o "$WORK/blend.elf" "$WORK/blend.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/blend_ld.err" || {
    report bad "the blend port does not link"
    sed 's/^/     /' "$WORK/blend_ld.err" | head -6
    exit 1
}
./target/debug/flint-kvm "$WORK/curves.elf" >"$WORK/curves_guest.out" 2>"$WORK/curves_guest.err" </dev/null
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the curve guest exits $guest_status"
    sed 's/^/     /' "$WORK/curves_guest.err" | head -6
    exit 1
fi
./target/debug/flint-kvm "$WORK/blend.elf" >"$WORK/blend_guest.out" 2>"$WORK/blend_guest.err" </dev/null
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the blend guest exits $guest_status"
    sed 's/^/     /' "$WORK/blend_guest.err" | head -6
    exit 1
fi
cat "$WORK/curves_guest.out" "$WORK/blend_guest.out" >"$WORK/guest.out"
sed 's/null/none/g' "$WORK/ts.out" >"$WORK/ts.norm"
sed 's/null/none/g' "$WORK/guest.out" >"$WORK/guest.norm"
if ! cmp -s "$WORK/ts.norm" "$WORK/guest.norm"; then
    report bad "the guest prints different bytes than the original"
    diff -u "$WORK/ts.norm" "$WORK/guest.norm" | sed 's/^/     /' | head -12
    exit 1
fi
if ! cmp -s "$WORK/flint.norm" "$WORK/guest.norm"; then
    report bad "the guest prints different bytes than the host"
    diff -u "$WORK/flint.norm" "$WORK/guest.norm" | sed 's/^/     /' | head -12
    exit 1
fi
report ok "the guest prints the same bytes as the host and as the original"

step "check 5: what the port does not cover is named"
MISSING=(
  "sorting: median() and valueScore() need sorting, and Flint has no sort"
  "Candidate object: blend's deal score takes a Candidate in the original, and the port flattens it"
  "history: price history (hist) is a parameter the port does not model"
)
report ok "${#MISSING[@]} absences named rather than papered over"

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1
