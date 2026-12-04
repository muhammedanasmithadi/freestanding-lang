#!/usr/bin/env bash
# The stage 7 bar. Every stress program must run on the host and boot on the
# guest, and the two must agree byte for byte and status for status.
#
#   PASS <n> stress programs agree on both machines
#   FAIL <name> ...
#
# The stress corpus is where a language feature is *combined* with every other,
# so a feature that works alone and breaks in combination is what this catches.
# It also keeps the corpus from rotting: a program nobody runs is a program that
# can silently stop working.
#
# Exits nonzero on any mismatch.

set -uo pipefail

cd "$(dirname "$0")/.."

if [ ! -e /dev/kvm ]; then
    echo "/dev/kvm is absent, so no guest can run here"
    exit 2
fi

for tool in as ld; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "$tool is not on PATH, and the guest image needs it"
        exit 2
    fi
done

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

failures=0
ran=0

step() { printf '\n== %s\n' "$1"; }

report() {
    if [ "$1" = ok ]; then
        printf 'PASS %s\n' "$2"
    else
        printf 'FAIL %s\n' "$2"
        failures=$((failures + 1))
    fi
}

step "check 1: build the driver and the guest runtime archive"
if cargo build -q -p flintc 2>"$WORK/driver.err" \
    && cargo build -q -p flint-rt --target x86_64-unknown-none --profile release \
        --no-default-features 2>"$WORK/rt.err"; then
    report ok "the driver and the guest archive build"
else
    report bad "the build failed"
    sed 's/^/     /' "$WORK/driver.err" "$WORK/rt.err"
    printf '\nOne build failed, so no guest can boot.\n'
    exit 1
fi

step "check 2: every stress program runs on the host and boots on the guest"

# The status each program is named for. A trap reports 134 and a program that
# is a checker case reports 1, because a refused program never runs.
#
# guards is not on the trap list. It counts to a thousand, which used to
# exhaust the 32 KiB a program was given, so it was listed as a trap by
# accident rather than by intent: the program was written to print five values
# and it died on the stack instead. The 224 KiB capacity lets it answer what it
# was written to answer, on the host and on the guest, and the list now says so.
want_status() {
    case "$1" in
        arraytraps|divmin|remmin|safe|negmin|assertfail|floattrap|floatovf|floatzero)
            echo 134
            ;;
        checker) echo 1 ;;
        *) echo 0 ;;
    esac
}

for source in examples/stress/*.fl; do
    name=$(basename "$source" .fl)
    want=$(want_status "$name")

    "./target/debug/flintc" "$source" --run >"$WORK/$name.host" 2>&1 </dev/null
    host_status=$?

    if [ "$host_status" != "$want" ]; then
        report bad "$name exits $host_status on the host, and $want is wanted"
        sed 's/^/     /' "$WORK/$name.host" | head -6
        continue
    fi
    # A refused program lowers to no image at all, so the guest has nothing to
    # boot and its place in the corpus is the refusal itself.
    if [ "$want" = 1 ]; then
        if [ -s "$WORK/$name.host" ] && grep -q '^E_' "$WORK/$name.host"; then
            ran=$((ran + 1))
            continue
        fi
        report bad "$name exits 1 without a checker diagnostic"
        continue
    fi

    image="$WORK/$name.elf"
    "./target/debug/flintc" --emit "$source" -o "$WORK/$name.s" 2>"$WORK/$name.emit.err" \
        || { report bad "$name does not lower"; continue; }
    as --64 "$WORK/$name.s" -o "$WORK/$name.o" 2>"$WORK/$name.as.err" \
        || { report bad "$name does not assemble"; continue; }
    ld -e _start --static -o "$image" "$WORK/$name.o" \
        target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/$name.ld.err" \
        || { report bad "$name does not link"; continue; }

    "./target/debug/flint-kvm" "$image" >"$WORK/$name.guest" 2>"$WORK/$name.guesterr" </dev/null
    guest_status=$?

    # A refused program never lowers to an image, so its guest run is the host
    # run with nothing behind it. Both numbers and bytes must still agree.
    if [ "$guest_status" != "$want" ]; then
        report bad "$name exits $guest_status on the guest, and $want is wanted"
        sed 's/^/     /' "$WORK/$name.guesterr" | head -6
        continue
    fi
    # A program that computes and shows nothing is allowed to show nothing, so
    # the bytes only have to agree when there are bytes to agree about.
    if ! cmp -s "$WORK/$name.host" "$WORK/$name.guest"; then
        report bad "$name prints different bytes on the guest than on the host"
        diff -u "$WORK/$name.host" "$WORK/$name.guest" | sed 's/^/     /' | head -12
        continue
    fi

    ran=$((ran + 1))
done

if [ "$ran" -ge 20 ]; then
    report ok "$ran stress programs agree on both machines, byte for byte"
else
    report bad "only $ran stress programs ran, and the bar wants 20"
fi

step "check 3: every trap the corpus names is reported, not hung"
trapped=0
for source in examples/stress/*.fl; do
    name=$(basename "$source" .fl)
    want=$(want_status "$name")
    if [ "$want" != 134 ]; then
        continue
    fi
    if grep -q '^flint: ' "$WORK/$name.host"; then
        trapped=$((trapped + 1))
    else
        report bad "$name exits 134 without printing a flint trap line"
    fi
done
if [ "$trapped" -ge 4 ]; then
    report ok "$trapped trapping programs each print their own trap line"
else
    report bad "only $trapped trapping programs printed a trap line"
fi

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1