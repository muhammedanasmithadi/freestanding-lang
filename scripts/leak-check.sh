#!/usr/bin/env bash
# The strictness bar. Every escape the language claims to close must be closed.
#
#   PASS <n> escapes refused or trapped, none ran
#   FAIL <name> ...
#
# The language's claim is that it is strict: no any, no cast, no null, no
# uninitialised value, no silent overflow, no value that does not exist. This
# gate writes a probe per escape and demands that the compiler refuses it or the
# runtime traps on it. A probe that RUNS is a leak, and it fails the gate.
#
# Exits nonzero on any leak.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

cargo build -q -p flintc 2>"$WORK/build.err" || {
    echo "the driver did not build"
    sed 's/^/     /' "$WORK/build.err"
    exit 1
}

DRIVER=./target/debug/flintc
leaks=0
probed=0

# A probe either compiles-and-runs (a leak), traps at 134 (closed), or is
# refused at compile time (closed).
probe() {
    local name="$1"
    local body="$2"
    local file="$WORK/$name.fl"
    printf '%s\nmain();\n' "$body" > "$file"
    # The status comes from the driver, never from a pipe.
    "$DRIVER" "$file" --run >"$WORK/$name.out" 2>&1 </dev/null
    local status=$?
    probed=$((probed + 1))
    case "$status" in
        0)
            printf 'FAIL %s ran, and no escape may run\n' "$name"
            sed 's/^/     /' "$WORK/$name.out" | head -3
            leaks=$((leaks + 1))
            ;;
        134)
            : # trapped: closed
            ;;
        1)
            : # refused at compile time: closed
            ;;
        *)
            printf 'FAIL %s exited %s, and 0, 1, or 134 was wanted\n' "$name" "$status"
            leaks=$((leaks + 1))
            ;;
    esac
}

probe type_unit_value 'fn main(): unit { let x: int = (); }'
probe type_bool_as_int 'fn main(): unit { let x: int = true; }'
probe type_str_as_int 'fn main(): unit { let x: int = "5"; }'
probe type_branch_mismatch 'fn main(): unit { let x: int = if (true) { 1 } else { "s" }; }'
probe type_option_as_int 'fn main(): unit { let x: int = Some(1); }'
probe type_record_as_int 'fn main(): unit { let x: int = { a: 1 }; }'
probe type_float_as_int 'fn main(): unit { let x: int = 1.5; }'
probe uninit_binding 'fn main(): unit { let x: int; }'
probe uninit_in_branch 'fn main(): unit { if (true) { let y: int; }; }'

probe div_by_zero 'fn main(): unit { let x = 1 / 0; }'
probe rem_by_zero 'fn main(): unit { let x = 1 % 0; }'
probe neg_of_min 'fn main(): unit { let m = -9223372036854775807 - 1; let n = -m; }'
probe div_of_min 'fn main(): unit { let a = -9223372036854775807 - 1; let b = a / -1; }'
probe sum_overflow 'fn main(): unit { let x = 9223372036854775807 + 1; }'
probe mul_overflow 'fn main(): unit { let x = 9223372036854775807 * 2; }'

probe float_div_zero 'fn main(): unit { let f = 1.0 / 0.0; }'
probe float_neg_zero 'fn main(): unit { let f = -0.0; }'
probe float_overflow 'fn main(): unit { let f = 1e300 * 1e300; }'

probe oob_string_index 'fn main(): unit { let s = "abc"; let b = flint_rt_str_at(s, 9); }'
probe oob_block_index 'fn main(): unit { let xs: [int] = [1]; let i = 99; flint_rt_put_i64(xs[i]); }'
probe oob_block_negative 'fn main(): unit { let xs: [int] = [1]; let i = 0 - 1; flint_rt_put_i64(xs[i]); }'

probe stack_exhausted 'fn down(n: int): int { if (n == 0) { return 0; } else { return down(n + 1); } }\nfn main(): unit { let x = down(1); }'

printf '\n== summary\n'
if [ "$leaks" = 0 ]; then
    printf 'PASS %s escapes refused or trapped, none ran\n' "$probed"
    echo "all checks pass"
    exit 0
fi
printf '%s of %s probes leaked\n' "$leaks" "$probed"
exit 1