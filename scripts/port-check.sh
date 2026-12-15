#!/usr/bin/env bash
# The stage 6 bar. One real TypeScript module, ported to Flint, must produce the
# same bytes the module produces, on the host and on the machine.
#
#   scripts/ts-reference.mjs   the module itself, run in Node
#   flintc --run                the port, hosted on Linux
#   flint-kvm                  the port, booted with no operating system
#
# Exits nonzero on any disagreement.

set -uo pipefail

cd "$(dirname "$0")/.."

if ! command -v node >/dev/null 2>&1; then
    echo "node is not on PATH, and the reference side runs in Node"
    exit 2
fi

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

step "check 1: the TypeScript module still answers"
if [ -f /home/anas/Projects/gst-validator/src/gst.js ]; then
    report ok "the module is at /home/anas/Projects/gst-validator/src/gst.js"
else
    report bad "the module is not where the reference script looks for it"
fi

step "check 2: build the port on the host and on the machine"
if cargo build -q -p flintc 2>"$WORK/driver.err" \
    && cargo build -q -p flint-kvm 2>"$WORK/kvm.err" \
    && cargo build -q -p flint-rt --target x86_64-unknown-none --profile release \
        --no-default-features 2>"$WORK/rt.err"; then
    report ok "the host driver, the loader, and the guest archive build"
else
    report bad "the build failed"
    sed 's/^/     /' "$WORK/driver.err" "$WORK/kvm.err" "$WORK/rt.err"
    printf '\nOne build failed, so neither side can run.\n'
    exit 1
fi

node scripts/ts-reference.mjs >"$WORK/reference.out" 2>"$WORK/reference.err"
if [ -s "$WORK/reference.out" ]; then
    lines=$(grep -c . "$WORK/reference.out")
    report ok "the module answered $lines inputs"
else
    report bad "the module answered nothing"
    sed 's/^/     /' "$WORK/reference.err"
    exit 1
fi

step "check 3: the port matches the module on the host"
"./target/debug/flintc" examples/ported/gstin.fl --run >"$WORK/host.out" 2>"$WORK/host.err" </dev/null
host_status=$?
if [ "$host_status" != "0" ]; then
    report bad "the port refused to build or run"
    sed 's/^/     /' "$WORK/host.err"
elif diff -q "$WORK/reference.out" "$WORK/host.out" >/dev/null; then
    report ok "the port prints the same bytes the module prints"
else
    report bad "the port and the module disagree"
    diff -u "$WORK/reference.out" "$WORK/host.out" | sed 's/^/     /' | head -12
fi

step "check 4: the port matches the module on the machine"
"./target/debug/flintc" --emit examples/ported/gstin.fl -o "$WORK/gstin.s" 2>"$WORK/emit.err" \
    || { report bad "the port does not lower"; sed 's/^/     /' "$WORK/emit.err"; }
as --64 "$WORK/gstin.s" -o "$WORK/gstin.o" 2>"$WORK/gstin.as.err" \
    || { report bad "the port does not assemble"; sed 's/^/     /' "$WORK/gstin.as.err"; }
ld -e _start --static -o "$WORK/gstin.elf" "$WORK/gstin.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/gstin.ld.err" \
    || { report bad "the port does not link"; sed 's/^/     /' "$WORK/gstin.ld.err"; }
if [ -f "$WORK/gstin.elf" ]; then
    "./target/debug/flint-kvm" "$WORK/gstin.elf" >"$WORK/guest.out" 2>"$WORK/guest.err" </dev/null
    guest_status=$?
    if [ "$guest_status" != "0" ]; then
        report bad "the port did not run on the machine"
        sed 's/^/     /' "$WORK/guest.err"
    elif diff -q "$WORK/reference.out" "$WORK/guest.out" >/dev/null; then
        report ok "the port prints the same bytes on the machine with no OS"
    else
        report bad "the port and the module disagree on the machine"
        diff -u "$WORK/reference.out" "$WORK/guest.out" | sed 's/^/     /' | head -12
    fi
else
    # The image did not build, so the guest comparison never happened. Silently
    # dropping it leaves the gate's summary claiming a check it could not have
    # made, which is the shape of the two "Skipped, and exit 0" defects fixed
    # elsewhere in this suite.
    report bad "the image did not build, so the guest comparison never ran"
    echo "     nothing to compare on the machine with no OS"
fi

step "check 5: the port is covered by the workspace suite"
if cargo test --workspace --quiet >"$WORK/test.log" 2>&1; then
    report ok "the workspace tests pass with the port in place"
else
    report bad "the workspace tests failed"
    grep -E "FAILED|failures:" "$WORK/test.log" | head -8 | sed 's/^/     /'
fi

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1