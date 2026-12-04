#!/usr/bin/env bash
# The printer bar. Every Flint program in the corpus must print to a form that
# reparses to itself, and a printed program must answer what its original
# answered.
#
#   PASS <n> programs round trip, behave, and read canonically
#   FAIL <name> ...
#
# The printer is the language's own, so the canonical form is what a formatter and
# a tutorial both speak. A program that does not round trip is one whose tools
# disagree with its compiler.
#
# Exits nonzero on any mismatch.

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
total=0
bad=0

for source in $(find examples -name '*.fl' | sort); do
    total=$((total + 1))
    name=$(basename "$source")

    # The printed copy lives beside the original, so a relative use path still
    # resolves, and it is removed before the next program.
    copy="$(dirname "$source")/.roundtrip.fl"
    "$DRIVER" "$source" --print >"$copy" 2>"$WORK/print.err" || {
        printf 'FAIL %s did not print\n' "$name"
        sed 's/^/     /' "$WORK/print.err" | head -3
        bad=$((bad + 1))
        continue
    }
    "$DRIVER" "$copy" --print >"$WORK/second" 2>/dev/null
    if ! cmp -s "$copy" "$WORK/second"; then
        printf 'FAIL %s does not round trip\n' "$name"
        bad=$((bad + 1))
        rm -f "$copy"
        continue
    fi

    # The printed copy must answer what the original answered. A diagnostic
    # names the file it came from, and the two files have different names, so
    # the path is normalized out of the comparison.
    "$DRIVER" "$source" --run >"$WORK/a" 2>&1 </dev/null
    "$DRIVER" "$copy" --run >"$WORK/b" 2>&1 </dev/null
    rm -f "$copy"
    if ! cmp -s <(sed "s|$source|X|g" "$WORK/a") <(sed "s|$copy|X|g" "$WORK/b"); then
        printf 'FAIL %s answers differently when printed\n' "$name"
        diff -u "$WORK/a" "$WORK/b" | sed 's/^/     /' | head -10
        bad=$((bad + 1))
    fi
done

printf '\n== summary\n'
if [ "$bad" = 0 ]; then
    printf 'PASS %s programs round trip and behave identically\n' "$total"
    echo "all checks pass"
    exit 0
fi
printf '%s of %s programs failed\n' "$bad" "$total"
exit 1