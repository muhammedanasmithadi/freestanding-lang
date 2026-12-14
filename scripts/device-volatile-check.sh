#!/usr/bin/env bash
# The device register's bar: a program names one, writes it, and reads it back,
# on a machine with no operating system.
#
#   PASS the guest carried the writes to the port
#   FAIL the guest printed nothing, or the bytes differ
#
# examples/bare/ports.fl initialises the 8250 the way the runtime's own console
# does and writes three bytes through port 1016 (0x3f8). The runtime never prints
# anything for this program, so what the guest's serial port carries is what the
# program itself wrote.

set -uo pipefail
cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

SOURCE="examples/design/device.fl"
WANT="write_one=305419896
write_zero=0"

step() { printf '\n== %s\n' "$1"; }

step "check 1: the guest archive and the driver"
bash scripts/build-guest-archive.sh >/dev/null 2>"$WORK/rt.err" || {
    echo "the guest archive did not build"
    sed 's/^/     /' "$WORK/rt.err"
    exit 1
}
cargo build -q -p flintc 2>"$WORK/build.err" || {
    echo "the driver did not build"
    sed 's/^/     /' "$WORK/build.err"
    exit 1
}
echo "PASS both build"

step "check 2: the program checks"
if ! ./target/debug/flintc "$SOURCE" --check >/dev/null 2>"$WORK/check.err"; then
    echo "FAIL the program does not check"
    sed 's/^/     /' "$WORK/check.err"
    exit 1
fi
echo "PASS the program checks"

step "check 3: the hosted build answers with a trap, not with a default"
# A hosted process has no such memory, so a read is a trap rather than a zero.
# Answering zero would tell the program the device said nothing, which is a
# claim nobody made.
./target/debug/flintc "$SOURCE" --run >"$WORK/host" 2>"$WORK/host.err"
status=$?
if [ "$status" != 134 ]; then
    echo "FAIL the hosted build exits $status, and a register on a machine with no device traps with 134"
    sed 's/^/     /' "$WORK/host.err" | head -6
    exit 1
fi
if [ "$(tr -d '\n' < "$WORK/host")" != "flint: a device register was reached on a machine with no device" ]; then
    echo "FAIL the hosted build answered with something other than the trap"
    printf '     %q\n' "$(cat "$WORK/host")"
    exit 1
fi
echo "PASS the hosted build traps with the message the spec states"

step "check 4: the guest carries the register's answers"
./target/debug/flintc "$SOURCE" --emit -o "$WORK/image.s" >/dev/null 2>"$WORK/emit.err" || {
    echo "FAIL the program did not lower"
    sed 's/^/     /' "$WORK/emit.err"
    exit 1
}
if ! as --64 "$WORK/image.s" -o "$WORK/image.o" 2>"$WORK/as.err"; then
    echo "FAIL the program did not assemble"
    sed 's/^/     /' "$WORK/as.err" | head -6
    exit 1
fi
if ! ld -e _start -Ttext 0x400000 --static -o "$WORK/image.elf" \
        "$WORK/image.o" target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err"; then
    echo "FAIL the image did not link"
    sed 's/^/     /' "$WORK/ld.err" | head -6
    exit 1
fi
./target/debug/flint-kvm "$WORK/image.elf" >"$WORK/guest" 2>"$WORK/guest.err"
status=$?
if [ "$status" != 0 ]; then
    echo "FAIL the guest exits $status"
    sed 's/^/     /' "$WORK/guest.err" | head -6
    exit 1
fi
if [ "$(tr -d '\n' < "$WORK/guest")" != "$(printf '%s' "$WANT" | tr -d '\n')" ]; then
    echo "FAIL the guest's output differs from what the program wrote"
    printf '     want %q\n     have %q\n' "$WANT" "$(cat "$WORK/guest")"
    exit 1
fi
echo "PASS the guest's serial port carries $WANT, written by the program"

step "check 5: the workspace suite still passes"
if cargo test --workspace --quiet >"$WORK/test.log" 2>&1; then
    echo "PASS the workspace tests pass"
else
    echo "FAIL the workspace tests fail"
    sed 's/^/     /' "$WORK/test.log" | tail -20
    exit 1
fi

printf '\nall checks pass\n'
exit 0