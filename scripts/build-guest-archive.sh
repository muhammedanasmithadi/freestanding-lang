#!/usr/bin/env bash
# Build the guest runtime archive, and only the guest runtime archive.
#
# The profile matters. A bare `cargo build -p flint-rt --target
# x86_64-unknown-none` writes the *debug* archive and leaves the release one
# untouched, so a guest links against a stale archive that silently lacks every
# symbol added since it was last built. The link then fails on a symbol that is
# plainly in the source, which reads as a compiler bug and is not one.
#
# Every gate that links a guest calls this, and so should anything else that
# wants to boot one.

set -euo pipefail

cd "$(dirname "$0")/.."

cargo build -q -p flint-rt \
    --target x86_64-unknown-none \
    --profile release \
    --no-default-features

ARCHIVE=target/x86_64-unknown-none/release/libflint_rt.a
if [ ! -f "$ARCHIVE" ]; then
    echo "the guest archive did not appear at $ARCHIVE" >&2
    exit 1
fi
echo "$ARCHIVE"