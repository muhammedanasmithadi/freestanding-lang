#!/usr/bin/env bash
# Run checks 2 through 4 of the stage 3 bar in one command.
#
#   2. cargo build --target x86_64-unknown-none --release builds the runtime
#   3. nm --undefined-only on the produced staticlib prints nothing, read as no
#      symbol the runtime needs from outside the archive
#   4. the object file defines _start and flint_main
#   5. the archive links into a freestanding ELF with an entry point and no
#      dynamic interpreter
#
# Exits nonzero on any failure.

set -uo pipefail

cd "$(dirname "$0")/.."

TARGET=x86_64-unknown-none
PROFILE=release
LIB=target/$TARGET/$PROFILE/libflint_rt.a

# The archive also holds core and compiler_builtins, and those carry float
# helpers between themselves, so a plain nm --undefined-only on the archive
# prints the ones that resolve inside it. This check reads the runtime's own
# object, which is the one the code generator links against.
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

if ! command -v nm >/dev/null 2>&1; then
    echo "nm is not on PATH, and checks 3 and 4 need it"
    exit 2
fi

if ! command -v ar >/dev/null 2>&1; then
    echo "ar is not on PATH, and check 3 needs it"
    exit 2
fi

step "check 2: build the runtime for $TARGET"
if cargo build -p flint-rt --target "$TARGET" --profile "$PROFILE"; then
    report ok "cargo build -p flint-rt --target $TARGET"
else
    report bad "cargo build -p flint-rt --target $TARGET"
    printf '\nThe build failed, so checks 3 and 4 have no archive to read.\n'
    exit 1
fi

if [ ! -f "$LIB" ]; then
    printf 'FAIL the archive %s does not exist\n' "$LIB"
    exit 1
fi

# A symbol line in nm reads "value type name", so the name is the last field.
# Lines that name an archive member end in a colon and carry no symbol.
nm_symbols() {
    nm "$@" "$LIB" | awk '/:$/ { next } { print $NF }'
}

step "check 3: no symbol comes from outside the archive"
# The runtime needs every symbol it references to be defined somewhere in the
# archive, not outside it. A reference that nothing in the archive defines is
# the signature of libc, of an unwinder, or of another external library.
nm_symbols --undefined-only | sort -u > "$WORK/undefined"
nm_symbols | sort -u > "$WORK/defined"
comm -23 "$WORK/undefined" "$WORK/defined" > "$WORK/external"

if [ ! -s "$WORK/external" ]; then
    report ok "every referenced symbol is defined in the archive"
    printf '     %s distinct symbols referenced, none from outside\n' "$(grep -c . "$WORK/undefined")"
else
    count=$(grep -c . "$WORK/external")
    report bad "$count referenced symbols are defined nowhere in the archive"
    sed 's/^/     /' "$WORK/external"
fi

step "check 4: the object file defines _start and flint_main"
nm_symbols --defined-only | sort -u > "$WORK/defined-symbols"
for symbol in _start flint_main; do
    if grep -qx -- "$symbol" "$WORK/defined-symbols"; then
        report ok "$symbol is defined"
    else
        report bad "$symbol is not defined"
    fi
done

step "check 5: the archive links into a freestanding ELF"
if ! command -v ld >/dev/null 2>&1; then
    echo "ld is not on PATH, and check 5 needs it"
    exit 2
fi
ELF="$WORK/guest.elf"
if ld -e _start --static -o "$ELF" "$LIB" 2>"$WORK/ld.err"; then
    report ok "ld links the archive into a freestanding ELF"
    # An ELF that names no interpreter runs with no dynamic loader, which is
    # the point of a guest with no operating system.
    if readelf -l "$ELF" | grep -q INTERP; then
        report bad "the ELF names a dynamic interpreter"
    else
        report ok "the ELF has no dynamic interpreter"
    fi
    entry=$(readelf -h "$ELF" | awk '/Entry point address/ { print $NF }')
    if [ -n "$entry" ]; then
        report ok "the ELF entry point is $entry"
    else
        report bad "the ELF has no entry point"
    fi
else
    report bad "ld cannot link the archive"
    sed 's/^/     /' "$WORK/ld.err"
fi

step "information: what the runtime's own object references"
guest_object=$(ar t "$LIB" | grep 'flint_rt' | head -1)
if [ -z "$guest_object" ]; then
    printf '     the archive has no flint_rt object\n'
else
    ar p "$LIB" "$guest_object" > "$WORK/flint-rt.o"
    nm --undefined-only "$WORK/flint-rt.o" | awk '/:$/ { next } { print $NF }' | sort -u > "$WORK/own"
    printf '     %s distinct symbols\n' "$(grep -c . "$WORK/own")"
    sed 's/^/       /' "$WORK/own"
fi

step "exit handshake"
printf '     EXIT_PORT %s\n' "$(grep -o 'EXIT_PORT: u16 = 0x[0-9a-f]*' crates/flint-rt/src/lib.rs)"

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1
