#!/usr/bin/env bash
# The port escape's bar: a program that names a device writes through it, on a
# machine with no operating system.
#
#   PASS the guest's serial port carries the bytes the program wrote
#   FAIL the guest prints nothing, or the bytes differ
#
# examples/bare/ports.fl initialises the 8250 the way the runtime's own console
# does and writes three bytes through port 1016 (0x3f8). The runtime never prints
# anything for this program, so what the guest's serial port carries is what the
# program itself wrote.

set -uo pipefail
cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

SOURCE="examples/bare/ports.fl"
WANT="Hi"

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

step "check 3: the guest writes through the port"
IMAGE="$WORK/ports.elf"
./target/debug/flintc --emit "$SOURCE" -o "$WORK/ports.s" 2>"$WORK/emit.err" || {
    echo "FAIL the program does not lower"
    sed 's/^/     /' "$WORK/emit.err"
    exit 1
}
as --64 "$WORK/ports.s" -o "$WORK/ports.o" 2>"$WORK/as.err" || {
    echo "FAIL the program does not assemble"
    sed 's/^/     /' "$WORK/as.err"
    exit 1
}
ld -e _start --static -o "$IMAGE" "$WORK/ports.o" \
    target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/ld.err" || {
    echo "FAIL the program does not link"
    sed 's/^/     /' "$WORK/ld.err"
    exit 1
}
./target/debug/flint-kvm "$IMAGE" >"$WORK/guest" 2>"$WORK/guest.err"
status=$?
if [ "$status" != 0 ]; then
    echo "FAIL the guest exits $status"
    sed 's/^/     /' "$WORK/guest.err" | head -6
    exit 1
fi
if [ "$(tr -d '\\n' < "$WORK/guest")" != "$WANT" ]; then
    echo "FAIL the guest's serial port carries different bytes"
    printf '     want %q\\n     have %q\\n' "$WANT" "$(cat "$WORK/guest")"
    exit 1
fi
echo "PASS the guest's serial port carries $WANT, written by the program"

step "check 4: the release build of the loader boots the same guest"
# The loader asks the kernel for two numbers with ioctls that take no argument,
# and the kernel refuses a request whose argument is not null. A call that
# leaves that register undefined therefore works in a debug build and fails in
# a release one, and every other gate uses the debug build. The release loader
# is booted here so that a difference between the two cannot hide again.
cargo build --release -q -p flint-kvm 2>"$WORK/loader.err" || {
    echo "FAIL the release loader did not build"
    sed 's/^/     /' "$WORK/loader.err"
    exit 1
}
./target/release/flint-kvm "$IMAGE" >"$WORK/guest_release" 2>"$WORK/guest_release.err"
status=$?
if [ "$status" != 0 ]; then
    echo "FAIL the release loader exits $status"
    sed 's/^/     /' "$WORK/guest_release.err" | head -6
    exit 1
fi
if [ "$(tr -d '\\n' < "$WORK/guest_release")" != "$WANT" ]; then
    echo "FAIL the release loader's guest carries different bytes"
    printf '     want %q\\n     have %q\\n' "$WANT" "$(cat "$WORK/guest_release")"
    exit 1
fi
echo "PASS the release loader boots the guest and the bytes agree"

step "check 5: the workspace suite still passes"
if cargo test --workspace --quiet >"$WORK/test.log" 2>&1; then
    echo "PASS the workspace tests pass"
else
    echo "FAIL the workspace tests fail"
    sed 's/^/     /' "$WORK/test.log" | head -12
    exit 1
fi

printf '\n== summary\\n'
echo "a Flint program named a port and wrote through it"
echo "all checks pass"
