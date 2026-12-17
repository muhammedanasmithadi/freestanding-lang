#!/usr/bin/env bash
# The bare-metal scheduler's bar: agree with the rule, on the host and on a
# machine with no operating system.
#
#   PASS both machines agree with the reference, byte for byte
#   FAIL a machine disagrees, or does not build
#
# The reference is scripts/scheduler-reference.py, which derives the trace from
# the rule rather than storing it, so a changed schedule shows up as a
# disagreement rather than as a file somebody updated.

set -uo pipefail
cd "$(dirname "$0")/.."

SC_TMP=$(mktemp -d "${TMPDIR:-/tmp}/scheduler-check.XXXXXX")
trap 'rm -rf "$SC_TMP"' EXIT

if ! bash scripts/build-guest-archive.sh >/dev/null 2>"$SC_TMP/sc.err"; then
    echo "FAIL the guest archive did not build"
    sed 's/^/     /' "$SC_TMP/sc.err" | head -4
    exit 1
fi
if ! cargo build -q -p flintc -p flint-kvm 2>"$SC_TMP/sc2.err"; then
    echo "FAIL the driver did not build"
    sed 's/^/     /' "$SC_TMP/sc2.err" | head -4
    exit 1
fi

python3 scripts/scheduler-reference.py
