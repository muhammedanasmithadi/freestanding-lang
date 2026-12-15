#!/usr/bin/env bash
# The battle bar. One program that combines every construct, run on the host and
# booted on a guest with no operating system, and the two must agree.
#
#   PASS <n> combined checks agree on the host and on the guest
#   FAIL <name> ...
#
# The bugs this project has found were never in one feature. They were in
# combinations: a record holding an option, a spread inside a function, a value
# named at the wrong scope. A feature tested alone answers correctly beside
# nothing and wrongly beside everything, so this gate is one program that puts
# them beside each other.
#
# Exits nonzero on any mismatch.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

failures=0
checks=0

step() { printf '\n== %s\n' "$1"; }
report() {
    if [ "$1" = ok ]; then
        printf 'PASS %s\n' "$2"
    else
        printf 'FAIL %s\n' "$2"
        failures=$((failures + 1))
    fi
}

PROGRAM=examples/stress/combined.fl

step "check 1: build the driver and the guest runtime archive"
if cargo build -q -p flintc 2>"$WORK/driver.err" \
    && cargo build -q -p flint-rt --target x86_64-unknown-none --profile release \
        --no-default-features 2>"$WORK/rt.err"; then
    report ok "the driver and the guest archive build"
else
    report bad "the build failed"
    sed 's/^/     /' "$WORK/driver.err" "$WORK/rt.err"
    printf '\nOne build failed, so nothing can be compared.\n'
    exit 1
fi

step "check 2: the combined program runs on the host"
./target/debug/flintc "$PROGRAM" --run >"$WORK/host" 2>"$WORK/host.err" </dev/null
host_status=$?
if [ "$host_status" != 0 ]; then
    report bad "the program exits $host_status on the host"
    sed 's/^/     /' "$WORK/host.err" | head -8
    exit 1
fi
report ok "the program runs on the host"

step "check 3: the same program boots on a guest with no operating system"
if [ ! -e /dev/kvm ] || ! command -v as >/dev/null 2>&1 || ! command -v ld >/dev/null 2>&1; then
    # A skipped check is not a passed check. Exiting zero here would let the
    # gate print "all checks pass" on a machine that never booted the program,
    # which is the one outcome the reader relies on it not to produce. Two is
    # this suite's code for "this machine cannot run it".
    echo "Skipped, because no guest can run here"
    exit 2
fi
./target/debug/flintc --emit "$PROGRAM" -o "$WORK/combined.s" 2>"$WORK/emit.err" \
    && as --64 "$WORK/combined.s" -o "$WORK/combined.o" 2>"$WORK/as.err" \
    && ld -e _start --static -o "$WORK/combined.elf" "$WORK/combined.o" \
        target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err"
if [ ! -f "$WORK/combined.elf" ]; then
    report bad "the program did not lower to a guest image"
    sed 's/^/     /' "$WORK/emit.err" "$WORK/as.err" "$WORK/ld.err" | head -8
    exit 1
fi
./target/debug/flint-kvm "$WORK/combined.elf" >"$WORK/guest" 2>"$WORK/guest.err" </dev/null
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the guest exits $guest_status"
    sed 's/^/     /' "$WORK/guest.err" | head -8
    exit 1
fi
report ok "the program boots on the guest with no OS"

step "check 4: the two machines agree byte for byte"
if cmp -s "$WORK/host" "$WORK/guest"; then
    report ok "$(wc -l <"$WORK/host") lines of output agree byte for byte"
else
    report bad "the guest prints different bytes than the host"
    diff -u "$WORK/host" "$WORK/guest" | sed 's/^/     /' | head -20
fi

step "check 5: the combined program asserts what it computes"
# The program asserts one invariant, so a run that passes is a run that checked
# itself rather than one that merely printed.
if grep -q 'assert nested_call(2, 0) > 0' "$PROGRAM"; then
    report ok "the program carries an assertion, and a failed one would exit 134"
else
    report bad "the program carries no assertion to fail"
fi

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1