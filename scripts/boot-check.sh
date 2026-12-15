#!/usr/bin/env bash
# The stage 5 bar. Every example pair must boot under KVM and print the same
# bytes the host build prints, with the same exit status.
#
#   PASS <n> example pairs boot byte for byte and status for status
#   FAIL <name> ...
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

step() { printf '\n== %s\n' "$1"; }

report() {
    if [ "$1" = ok ]; then
        printf 'PASS %s\n' "$2"
    else
        printf 'FAIL %s\n' "$2"
        failures=$((failures + 1))
    fi
}

step "check 1: build the host driver and the guest runtime archive"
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

step "check 2: every example pair boots and agrees"
pairs=0
# The bare-metal programs are in their own directory, and a program that boots on
# one machine and not the other is the failure this gate exists to catch, so the
# directory is walked with the same rule rather than left to its own gate.
# The one program in the bare directory whose answer is a guest's. It names a
# port, a hosted process has no such port, and the host's own answer is the stack
# exhaustion of a million polls; the guest's is two bytes on the wire. The two
# machines cannot agree, which is why that pair is gated by
# scripts/device-port-check.sh and not by a gate whose rule is agreement.
GUEST_ONLY="ports"
for source in examples/bare/*.fl examples/codegen/*.fl; do
    name=$(basename "$source" .fl)
    case " $GUEST_ONLY " in *" $name "*) continue ;; esac
    # The answer file sits beside its source, because the bare programs and the
    # codegen ones are two directories and one of each kind has an answer named
    # after it. Looking in one directory for both named three programs as having
    # no answer at all, and the gate then reported FAIL and passed anyway.
    expected="$(dirname "$source")/$name.expected"
    if [ ! -f "$expected" ]; then
        report bad "$name has no .expected file beside it"
        continue
    fi
    image="$WORK/$name.elf"
    # An input file, when the example has one, is fed to both machines. The
    # host reads it on standard input and the guest finds it waiting on its
    # serial port, so the two are given the same bytes.
    input="$(dirname "$source")/$name.input"
    feeds=""
    if [ -f "$input" ]; then
        feeds="--input $input"
    fi

    ./target/debug/flintc --emit "$source" -o "$WORK/$name.s" 2>"$WORK/$name.emit.err" \
        || { report bad "$name does not lower"; continue; }
    as --64 "$WORK/$name.s" -o "$WORK/$name.o" 2>"$WORK/$name.as.err" \
        || { report bad "$name does not assemble"; continue; }
    ld -e _start --static -o "$image" "$WORK/$name.o" \
        target/x86_64-unknown-none/release/libflint_rt.a 2>"$WORK/$name.ld.err" \
        || { report bad "$name does not link"; continue; }

    # The host runs with the same bytes, so a claim that holds on one machine
    # and not the other is the one this gate exists to catch.
    if [ -f "$input" ]; then
        ./target/debug/flintc "$source" --run <"$input" >"$WORK/$name.host" 2>&1
    else
        ./target/debug/flintc "$source" --run >"$WORK/$name.host" 2>&1 </dev/null
    fi
    if ! cmp -s "$expected" "$WORK/$name.host"; then
        report bad "$name prints different bytes on the host than it prints in .expected"
        diff -u "$expected" "$WORK/$name.host" | sed 's/^/     /' | head -12
        continue
    fi

    "./target/debug/flint-kvm" $feeds "$image" >"$WORK/$name.run" 2>"$WORK/$name.runerr" </dev/null
    status=$?
    want=0
    case " division_by_zero remainder_by_zero overflow_add overflow_mul overflow_sub stack_overflow " in
        *" $name "*) want=134 ;;
    esac

    pairs=$((pairs + 1))
    if [ "$status" != "$want" ]; then
        report bad "$name exits $status, and $want is the wanted status"
        sed 's/^/     /' "$WORK/$name.runerr"
        continue
    fi
    if ! cmp -s "$expected" "$WORK/$name.run"; then
        report bad "$name prints different bytes than it prints on the host"
        diff -u "$expected" "$WORK/$name.run" | sed 's/^/     /' | head -12
        continue
    fi
done
if [ "$pairs" -ge 15 ]; then
    report ok "$pairs example pairs boot byte for byte and status for status"
else
    report bad "only $pairs example pairs booted, and the bar wants 15"
fi

step "check 3: the boot is a guest with no operating system"
example="$WORK/if_chain.elf"
if [ -f "$example" ]; then
    interp=$(readelf -l "$example" | grep -c INTERP)
    if [ "$interp" = "0" ]; then
        report ok "the booted image has no dynamic interpreter"
    else
        report bad "the booted image names a dynamic interpreter"
    fi
else
    report bad "no image was built to inspect"
fi

step "check 4: a recursion that never bottoms out is stopped, not hung"
# The language has no loop, so the only way to run forever is to recurse forever.
# The stack guard in every prologue catches that, which is what this checks.
cat >"$WORK/spin.fl" <<'EOF'
fn spin(n: int): int { if n == 0 { return 0; } else { return spin(n + 1); } }
spin(1);
EOF
./target/debug/flintc --emit "$WORK/spin.fl" -o "$WORK/spin.s" 2>"$WORK/spin.emit.err" </dev/null
if [ -f "$WORK/spin.s" ]; then
    as --64 "$WORK/spin.s" -o "$WORK/spin.o" 2>/dev/null
    ld -e _start --static -o "$WORK/spin.elf" "$WORK/spin.o" \
        target/x86_64-unknown-none/release/libflint_rt.a 2>/dev/null
    "./target/debug/flint-kvm" "$WORK/spin.elf" >"$WORK/spin.run" 2>"$WORK/spin.err" </dev/null
    status=$?
    if [ "$status" = "134" ] && grep -q "stack is exhausted" "$WORK/spin.run"; then
        report ok "a never returning recursion is stopped by the stack guard at 134"
    else
        report bad "the never returning recursion exited $status, and 134 was wanted"
        sed 's/^/     /' "$WORK/spin.run" "$WORK/spin.err"
    fi
else
    report bad "the spin program did not lower"
    sed 's/^/     /' "$WORK/spin.emit.err"
fi

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1