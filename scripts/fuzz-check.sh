#!/usr/bin/env bash
# The differential fuzzer: programs generated, interpreted twice, compared.
#
#   PASS <n> programs agreed
#   FAIL <seed> ...
#
# Every program is generated as a tree of statements, compiled, run, and read
# byte for byte against an interpretation of the same tree in Python with the
# language's own rules. A program that traps must trap with the message the
# runtime prints and the status 134; a program that runs must print the bytes
# the interpretation says it prints.
#
# Two generators run. The statement one covers loops, records, arrays,
# strings, `match`, asserts, the accumulator and its one-owner backstop, and
# the order things are evaluated in. The expression one covers arithmetic trees
# with traps in every corner, and the two of them find different things.
#
# The device register is deliberately not generated. A register read is a
# guest-only behaviour, so a hosted build answers with the device's own trap
# and a generated program would compare that trap against the same trap without
# ever reaching the load. The register's fuzz-equivalent is
# scripts/safety-audit-check.py, which classifies every refusal, and
# scripts/device-volatile-check.sh, which boots the program on a guest and reads
# the two answers back.
#
# The seeds are fixed, so a failure is the same failure on the next run and
# can be read. A wider sweep is the same command with other seeds and more
# programs.
#
# Exits nonzero on any disagreement.

set -uo pipefail

cd "$(dirname "$0")/.."

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

if [ ! -e target/debug/flintc ]; then
    cargo build -q -p flintc 2>"$WORK/build.err" || {
        echo "the driver did not build"
        sed 's/^/     /' "$WORK/build.err"
        exit 1
    }
fi

STATEMENTS=${FLINT_FUZZ_STATEMENTS:-300}
EXPRESSIONS=${FLINT_FUZZ_EXPRESSIONS:-300}

failed=0

echo "== the statement fuzzer"
if ! python3 scripts/fuzz-diff.py 1000 "$STATEMENTS" >"$WORK/stmt.out" 2>&1; then
    failed=$((failed + 1))
    cat "$WORK/stmt.out"
else
    cat "$WORK/stmt.out"
fi

echo "== the expression fuzzer"
if ! python3 scripts/fuzz-expr.py 1000 "$EXPRESSIONS" >"$WORK/expr.out" 2>&1; then
    failed=$((failed + 1))
    cat "$WORK/expr.out"
else
    cat "$WORK/expr.out"
fi

printf '\n== summary\n'
if [ "$failed" = 0 ]; then
    printf 'PASS %s programs agreed\n' "$((STATEMENTS + EXPRESSIONS))"
    echo "all checks pass"
    exit 0
fi
printf '%s generator(s) found a disagreement\n' "$failed"
exit 1
