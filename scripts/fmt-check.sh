#!/usr/bin/env bash
# The formatting bar. Every Flint program in the corpus must read canonically.
#
#   PASS <n> files are canonical
#   FAIL <name> ...
#
# The printer is the language's own, so a canonical file is the one the compiler
# would print and reparse. A corpus that drifts from its own printer is a corpus
# whose formatting no test covers, and the drift is invisible until a tool reads
# it wrong.
#
# Exits nonzero on any file that is not canonical.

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

files=0
wrong=0
for source in $(find examples -name '*.fl' | sort); do
    files=$((files + 1))
    if ! ./target/debug/flintc --fmt-check "$source" >"$WORK/out" 2>&1; then
        printf 'FAIL %s\n' "$source"
        sed 's/^/     /' "$WORK/out" | head -2
        wrong=$((wrong + 1))
    fi
done

printf '\n== summary\n'
if [ "$wrong" = 0 ]; then
    printf 'PASS %s files are canonical\n' "$files"
    echo "all checks pass"
    exit 0
fi
printf '%s of %s files are not canonical\n' "$wrong" "$files"
printf 'fix them with: flintc --format <file>\n'
exit 1