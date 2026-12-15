#!/usr/bin/env bash
# The soc port's bar: agree with the TypeScript original it ports, on the host
# and on a guest with no operating system.
#
#   PASS the port agrees with the original, and both machines agree
#   FAIL <case> disagrees, or one machine differs from the other
#
# The original is src/knowledge/soc.ts in phonescout, run through
# soc_reference.mjs under bun. A case the two disagree on is a port that is
# wrong, not a test that needs updating, so the oracle is run rather than stored.
#
# Exits nonzero on any disagreement.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

ORACLE_DIR="$HOME/Projects/phonescout"
ORACLE="$ORACLE_DIR/soc_reference.mjs"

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
(cd "$ORACLE_DIR" && bun "$ORACLE") >"$WORK/oracle" 2>"$WORK/oracle.err" || {
    echo "FAIL the oracle did not run"
    sed 's/^/     /' "$WORK/oracle.err" | head -6
    exit 1
}
lines=$(wc -l <"$WORK/oracle")
report ok "the original answers $lines cases"

step "check 3: the port answers on the host"
"./target/debug/flintc" examples/ported/soc.fl --run >"$WORK/host" 2>&1 </dev/null
host_status=$?
if [ "$host_status" != 0 ]; then
    report bad "the port exits $host_status on the host"
    sed 's/^/     /' "$WORK/host" | head -8
    exit 1
fi
if ! cmp -s "$WORK/oracle" "$WORK/host"; then
    report bad "the port prints different bytes than the original"
    diff -u "$WORK/oracle" "$WORK/host" | sed 's/^/     /' | head -20
    exit 1
fi
report ok "the port prints the same bytes on the host"

step "check 4: the port answers on the machine with no OS"
IMAGE="$WORK/soc.elf"
"./target/debug/flintc" --emit examples/ported/soc.fl -o "$WORK/soc.s" 2>"$WORK/emit.err" || {
    report bad "the port does not lower"
    sed 's/^/     /' "$WORK/emit.err" | head -6
    exit 1
}
as --64 "$WORK/soc.s" -o "$WORK/soc.o" 2>"$WORK/as.err" || {
    report bad "the port does not assemble"
    sed 's/^/     /' "$WORK/as.err" | head -6
    exit 1
}
ld -e _start --static -o "$IMAGE" "$WORK/soc.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err" || {
    report bad "the port does not link"
    sed 's/^/     /' "$WORK/ld.err" | head -6
    exit 1
}
"./target/debug/flint-kvm" "$IMAGE" >"$WORK/guest" 2>"$WORK/guest.err" </dev/null
guest_status=$?
if [ "$guest_status" != 0 ]; then
    report bad "the guest exits $guest_status"
    sed 's/^/     /' "$WORK/guest.err" | head -6
    exit 1
fi
if ! cmp -s "$WORK/oracle" "$WORK/guest"; then
    report bad "the port prints different bytes on the guest"
    diff -u "$WORK/oracle" "$WORK/guest" | sed 's/^/     /' | head -20
    exit 1
fi
report ok "the port prints the same bytes on the machine with no OS"

step "check 5: the port is covered by the workspace suite"
if cargo test -q -p flintc 2>"$WORK/test.err"; then
    report ok "the workspace tests pass with the port in place"
else
    report bad "the workspace tests fail with the port in place"
    sed 's/^/     /' "$WORK/test.err" | head -12
    exit 1
fi

printf '\n== summary\n'
echo "PASS $lines cases agree on the host and on the guest"
echo "all checks pass"