#!/usr/bin/env bash
# The port bar. The Flint port of parts of phonescout/src/core/normalize.ts must
# answer the TypeScript original byte for byte on every case the reference
# prints, on the host.
#
#   PASS <n> cases agree byte for byte
#   FAIL <name> ...
#
# The oracle is the original program itself, run by a harness that imports it, so
# a case the two disagree on is a port that is wrong and not a test that needs
# updating.
#
# The original also formats money as floating point, reads values typed
# `unknown`, parses URLs with the platform's own object, and matches five more
# regular expressions. The port has no type for any of those four, and this gate
# covers the functions whose answers Flint can spell. What it does not cover is
# the measurement, not an omission.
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

# The original lives in a sibling project, so the harness is found by name.
ORIGINAL=""
for candidate in \
    "../phonescout/normalize_reference.mjs" \
    "$HOME/Projects/phonescout/normalize_reference.mjs"; do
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

if [ ! -f examples/ported/normalize.fl ]; then
    report bad "the port examples/ported/normalize.fl is absent"
    exit 2
fi
report ok "the port is at examples/ported/normalize.fl"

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

step "check 4: the port answers on the host"
./target/debug/flintc examples/ported/normalize.fl --run >"$WORK/flint.out" 2>"$WORK/flint.err" </dev/null
status=$?
if [ "$status" != 0 ]; then
    report bad "the port exits $status on the host"
    sed 's/^/     /' "$WORK/flint.err" | head -8
    exit 1
fi
if cmp -s "$WORK/ts.out" "$WORK/flint.out"; then
    report ok "$(wc -l <"$WORK/flint.out") lines agree byte for byte"
else
    report bad "the port prints different bytes than the original"
    diff -u "$WORK/ts.out" "$WORK/flint.out" | sed 's/^/     /' | head -20
fi

step "check 4b: the port prints the same bytes on the machine with no OS"
# Every other port has this comparison and this one did not, so a guest-only
# regression would have passed every gate. The three outputs are compared --
# the original's, the host's, and the guest's -- and any pair that disagrees is
# a failure rather than a note.
./target/debug/flintc examples/ported/normalize.fl --emit -o "$WORK/normalize.s" 2>"$WORK/emit.err" || {
    report bad "the port does not lower"
    sed 's/^/     /' "$WORK/emit.err" | head -6
    exit 1
}
as --64 "$WORK/normalize.s" -o "$WORK/normalize.o" 2>"$WORK/as.err" || {
    report bad "the port does not assemble"
    sed 's/^/     /' "$WORK/as.err" | head -6
    exit 1
}
ld -e _start --static -o "$WORK/normalize.elf" "$WORK/normalize.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err" || {
    report bad "the port does not link"
    sed 's/^/     /' "$WORK/ld.err" | head -6
    exit 1
}
./target/debug/flint-kvm "$WORK/normalize.elf" >"$WORK/guest.out" 2>"$WORK/guest.err" </dev/null
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the guest exits $guest_status"
    sed 's/^/     /' "$WORK/guest.err" | head -6
    exit 1
fi
if ! cmp -s "$WORK/ts.out" "$WORK/guest.out"; then
    report bad "the guest prints different bytes than the original"
    diff -u "$WORK/ts.out" "$WORK/guest.out" | sed 's/^/     /' | head -12
    exit 1
fi
if ! cmp -s "$WORK/flint.out" "$WORK/guest.out"; then
    report bad "the guest prints different bytes than the host"
    diff -u "$WORK/flint.out" "$WORK/guest.out" | sed 's/^/     /' | head -12
    exit 1
fi
report ok "the guest prints the same bytes as the host and as the original"

step "check 5: what the port does not cover is named"
MISSING=(
  "floating point: money, percentage, and rating are real numbers, and a word holds an integer"
  "unknown: the original reads a value whose type it discovers at run time"
  "URL parsing: the original asks the platform for a pathname and a query"
  "regex: the original matches eight patterns, and a port classifies bytes"
  "batch: the original returns a list of records, and a port prints one line per case"
)
report ok "${#MISSING[@]} absences named rather than papered over"

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1