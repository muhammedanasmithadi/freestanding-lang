#!/usr/bin/env bash
# The port bar. The Flint port of letterpress/src/args.ts must answer the
# TypeScript original byte for byte on every case the reference prints, on the
# host and on a guest with no operating system.
#
#   PASS <n> cases agree byte for byte, on the host and on the guest
#   FAIL <name> ...
#
# The oracle is not output written here. It is the original program's own
# answer, printed by a harness that imports it, so a case the two disagree on
# is a port that is wrong and not a test that needs updating.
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
    "../letterpress/args_reference.mjs" \
    "$HOME/Projects/letterpress/args_reference.mjs"; do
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

if [ ! -f examples/ported/args.fl ]; then
    report bad "the port examples/ported/args.fl is absent"
    exit 2
fi
report ok "the port is at examples/ported/args.fl"

step "check 2: build the driver and the guest runtime archive"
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
./target/debug/flintc examples/ported/args.fl --run >"$WORK/flint.out" 2>"$WORK/flint.err" </dev/null
status=$?
if [ "$status" != 0 ]; then
    report bad "the port exits $status on the host"
    sed 's/^/     /' "$WORK/flint.err" | head -8
    exit 1
fi
if cmp -s "$WORK/ts.out" "$WORK/flint.out"; then
    report ok "$(wc -l <"$WORK/flint.out") lines agree byte for byte on the host"
else
    report bad "the port prints different bytes than the original"
    diff -u "$WORK/ts.out" "$WORK/flint.out" | sed 's/^/     /' | head -20
fi

step "check 5: the port answers on a guest with no operating system"
if [ -e /dev/kvm ] && command -v as >/dev/null 2>&1 && command -v ld >/dev/null 2>&1; then
    image="$WORK/args.elf"
    ./target/debug/flintc --emit examples/ported/args.fl -o "$WORK/args.s" 2>"$WORK/args.emit.err" \
        && as --64 "$WORK/args.s" -o "$WORK/args.o" 2>"$WORK/args.as.err" \
        && ld -e _start --static -o "$image" "$WORK/args.o" \
            target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/args.ld.err"
    if [ ! -f "$image" ]; then
        report bad "the port did not lower to a guest image"
        sed 's/^/     /' "$WORK/args.emit.err" "$WORK/args.as.err" "$WORK/args.ld.err" | head -8
    else
        "./target/debug/flint-kvm" "$image" >"$WORK/guest.out" 2>"$WORK/guest.err" </dev/null
        status=$?
        if [ "$status" != 0 ]; then
            report bad "the guest exits $status"
            sed 's/^/     /' "$WORK/guest.err" | head -8
        elif cmp -s "$WORK/ts.out" "$WORK/guest.out"; then
            report ok "the guest prints the same bytes the original prints"
        else
            report bad "the guest prints different bytes"
            diff -u "$WORK/ts.out" "$WORK/guest.out" | sed 's/^/     /' | head -20
        fi
    fi
else
    printf 'Skipped, because no guest can run here: '
    if [ ! -e /dev/kvm ]; then printf '/dev/kvm is absent. '
    fi
    if ! command -v as >/dev/null 2>&1; then printf 'as is not on PATH. '
    fi
    if ! command -v ld >/dev/null 2>&1; then printf 'ld is not on PATH. '
    fi
    printf '\n'
    # The guest half is the half that matters -- a claim that holds on the host
    # and not on the machine with no operating system is exactly the bug this
    # gate exists to catch -- so a machine that cannot run it reports a skip
    # rather than a pass.
    exit 2
fi

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1