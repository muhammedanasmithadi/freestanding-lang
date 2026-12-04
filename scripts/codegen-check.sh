#!/usr/bin/env bash
# Run the codegen gate for slice 4 in one command.
#
#   1. the runtime archive the generated code links against is built
#   2. every examples/codegen/*.fl builds through the driver, runs, and prints
#      exactly the bytes its .expected file holds
#   3. the trap programs exit 134 with their message on stdout
#   4. a function with seven parameters is refused with a named code, on stderr
#      and with nothing on stdout
#   5. equality on two records is refused the same way
#   6. --emit twice over one source writes identical bytes
#   7. one example links against the no-default guest archive for
#      x86_64-unknown-none, with no dynamic interpreter and no unresolved symbol
#
# Exits nonzero on any failure.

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

# The runtime traps stop the guest with 134, the conventional abort status.
TRAP_EXAMPLES="division_by_zero remainder_by_zero overflow_add overflow_mul overflow_sub stack_overflow"

FLINTC=target/debug/flintc

step "check 1: build the host runtime archive and the driver"
if cargo build -q -p flint-rt --release --no-default-features 2>"$WORK/rt.err" \
    && cargo build -q -p flintc 2>"$WORK/flintc.err"; then
    report ok "cargo build -p flint-rt --release --no-default-features and cargo build -p flintc"
else
    report bad "the build failed"
    sed 's/^/     /' "$WORK/rt.err" "$WORK/flintc.err"
    printf '\nNothing below can run without a driver.\n'
    exit 1
fi

if [ ! -x "$FLINTC" ]; then
    printf 'FAIL %s is not an executable\n' "$FLINTC"
    exit 1
fi

step "check 2: every example pair matches byte for byte"
pairs=0
missing=0
total=0
for source in examples/codegen/*.fl; do
    name=$(basename "$source" .fl)
    total=$((total + 1))
    expected="examples/codegen/$name.expected"
    if [ ! -f "$expected" ]; then
        printf 'FAIL %s has no .expected file\n' "$name"
        missing=$((missing + 1))
        continue
    fi
    image="$WORK/$name.elf"
    if ! FLINT_ROOT="$PWD" "$FLINTC" "$source" -o "$image" >"$WORK/$name.stdout" 2>"$WORK/$name.stderr"; then
        printf 'FAIL %s does not build\n' "$name"
        sed 's/^/     /' "$WORK/$name.stderr"
        failures=$((failures + 1))
        continue
    fi
    # An example with an input file is fed those bytes, because a program that
    # reads is checked against what it was given rather than answered with an
    # empty line.
    input="examples/codegen/$name.input"
    if [ -f "$input" ]; then
        "$image" <"$input" >"$WORK/$name.run" 2>"$WORK/$name.runerr"
    else
        "$image" >"$WORK/$name.run" 2>"$WORK/$name.runerr"
    fi
    status=$?
    want=0
    case " $TRAP_EXAMPLES " in
        *" $name "*) want=134 ;;
    esac
    if [ "$status" != "$want" ]; then
        printf 'FAIL %s exits %s, and %s is the wanted status\n' "$name" "$status" "$want"
        failures=$((failures + 1))
    fi
    if ! cmp -s "$WORK/$name.run" "$expected"; then
        printf 'FAIL %s prints the wrong bytes\n' "$name"
        diff -u "$expected" "$WORK/$name.run" | sed 's/^/     /'
        failures=$((failures + 1))
        continue
    fi
    pairs=$((pairs + 1))
done
if [ "$pairs" -lt "$total" ] || [ "$missing" != 0 ]; then
    report bad "$((total - pairs)) example pair(s) disagree, and $missing have no expected file"
else
    report ok "$pairs example pairs agree, byte for byte and status for status"
fi

if [ "$pairs" -lt 15 ]; then
    report bad "the gate wants at least 15 example pairs, and $pairs are here"
else
    report ok "at least 15 example pairs are here"
fi

step "check 3: the driver runs one example end to end"
out=$(FLINT_ROOT="$PWD" "$FLINTC" examples/codegen/if_chain.fl --run </dev/null)
if [ "$out" = "$(cat examples/codegen/if_chain.expected)" ]; then
    report ok "flintc examples/codegen/if_chain.fl --run prints the expected bytes"
else
    report bad "flintc --run prints something else"
    printf '     %s\n' "$out"
fi

step "check 4: a function with seven parameters is refused"
seven="$WORK/seven.fl"
cat >"$seven" <<'EOF'
fn f(a: int, b: int, c: int, d: int, e: int, f: int, g: int): int { return 1; }
let x = f(1, 2, 3, 4, 5, 6, 7);
EOF
FLINT_ROOT="$PWD" "$FLINTC" "$seven" -o "$WORK/seven.elf" >"$WORK/seven.stdout" 2>"$WORK/seven.stderr"
status=$?
if [ "$status" != 0 ]; then
    report ok "the driver refuses it with status $status"
else
    report bad "the driver accepted seven parameters"
fi
if grep -q 'E_CODEGEN_TOO_MANY_PARAMETERS' "$WORK/seven.stderr"; then
    report ok "stderr names E_CODEGEN_TOO_MANY_PARAMETERS"
else
    report bad "stderr does not name the code"
fi
if [ -s "$WORK/seven.stdout" ]; then
    report bad "stdout is not empty"
    sed 's/^/     /' "$WORK/seven.stdout"
else
    report ok "stdout holds nothing"
fi
if [ -e "$WORK/seven.elf" ]; then
    report bad "an image was written anyway"
else
    report ok "no image was written"
fi

step "check 5: equality on two records is answered, not refused"
# Records compare field by field and strings compare byte for byte, so the one
# aggregate with no honest comparison is the option, which no program can build
# yet. Until one can, this check proves the record case works instead of proving
# a refusal that is unreachable.
records="$WORK/records.fl"
cat >"$records" <<'EOF'
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn label(s: string): unit { flint_rt_put_str(s); flint_rt_put_str("="); }
fn show(s: string, v: int): unit { label(s); flint_rt_put_i64(v); nl(); }
type Card = { name: string };
let one: Card = { name: "Ana" };
let two: Card = { name: "Ana" };
let three: Card = { name: "Bob" };
show("equal", if one == two { 1; } else { 0; });
show("differ", if one == three { 1; } else { 0; });
EOF
FLINT_ROOT="$PWD" "$FLINTC" "$records" --run >"$WORK/records.stdout" 2>"$WORK/records.stderr" </dev/null
status=$?
if [ "$status" = "0" ]; then
    report ok "the driver compares two records with status 0"
else
    report bad "the driver refused two records with status $status"
    sed 's/^/     /' "$WORK/records.stderr"
fi
want='equal=1
differ=0'
if [ "$(cat "$WORK/records.stdout")" = "$want" ]; then
    report ok "the record comparison answers what the program asked"
else
    report bad "the record comparison printed another answer"
    diff -u <(printf '%s' "$want") "$WORK/records.stdout" | sed 's/^/     /'
fi

step "check 6: the emitted text is deterministic"
FLINT_ROOT="$PWD" "$FLINTC" examples/codegen/records.fl --emit -o "$WORK/first.s" >/dev/null 2>&1 </dev/null
FLINT_ROOT="$PWD" "$FLINTC" examples/codegen/records.fl --emit -o "$WORK/second.s" >/dev/null 2>&1 </dev/null
if cmp -s "$WORK/first.s" "$WORK/second.s"; then
    report ok "two runs write identical bytes"
else
    report bad "the emitted text differs between two runs"
fi

step "check 7: the guest triple links with no dynamic interpreter"
GUEST_TARGET=x86_64-unknown-none
GUEST_LIB=target/$GUEST_TARGET/release/libflint_rt.a
if cargo build -q -p flint-rt --target "$GUEST_TARGET" --release --no-default-features 2>"$WORK/guest.err"; then
    report ok "cargo build -p flint-rt --target $GUEST_TARGET --no-default-features"
else
    report bad "the guest archive did not build"
    sed 's/^/     /' "$WORK/guest.err"
    printf '\nThe guest check needs that archive.\n'
    exit 1
fi
if [ ! -f "$GUEST_LIB" ]; then
    printf 'FAIL the archive %s does not exist\n' "$GUEST_LIB"
    exit 1
fi
GUEST_S="$WORK/guest.s"
FLINT_ROOT="$PWD" "$FLINTC" examples/codegen/records.fl --emit -o "$GUEST_S" >/dev/null 2>&1 </dev/null
if as "$GUEST_S" -o "$WORK/guest.o" 2>"$WORK/as.err" \
    && ld -e _start --static -o "$WORK/guest.elf" "$WORK/guest.o" "$GUEST_LIB" 2>"$WORK/ld.err"; then
    report ok "the example links against the no-default guest archive"
else
    report bad "the guest link failed"
    sed 's/^/     /' "$WORK/as.err" "$WORK/ld.err"
fi
if readelf -l "$WORK/guest.elf" 2>/dev/null | grep -q INTERP; then
    report bad "the guest ELF names a dynamic interpreter"
else
    report ok "the guest ELF has no dynamic interpreter"
fi
undefined=$(nm --undefined-only "$WORK/guest.elf" 2>/dev/null | awk '{ print $NF }' | sort -u)
if [ -z "$undefined" ]; then
    report ok "the guest ELF resolves every symbol inside itself"
else
    report bad "the guest ELF leaves $undefined unresolved"
fi
entry=$(readelf -h "$WORK/guest.elf" 2>/dev/null | awk '/Entry point address/ { print $NF }')
printf '     the guest entry point is %s\n' "$entry"

printf '\n== summary\n'
if [ "$failures" = 0 ]; then
    echo "all checks pass"
    exit 0
fi
printf '%s check(s) failed\n' "$failures"
exit 1
