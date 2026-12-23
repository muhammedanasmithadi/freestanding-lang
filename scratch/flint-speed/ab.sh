#!/usr/bin/env bash
# Performance measurement harness for Flint codegen optimizations.
#
# Usage: ./ab.sh <benchmark.fl>
#
# Compiles the given Flint program with flintc --run, then executes it under
# valgrind callgrind to measure instruction counts (Ir). Reports the Ir count
# and wall-clock time.
#
# Prerequisites:
#   - cargo (to build flintc if needed)
#   - valgrind (for callgrind instruction counting)

set -euo

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

BENCHMARK="${1:-}"
if [ -z "$BENCHMARK" ]; then
    echo "Usage: $0 <benchmark.fl>"
    echo "Available benchmarks:"
    ls "$SCRIPT_DIR/benchmarks/"*.fl 2>/dev/null | sed "s|$SCRIPT_DIR/benchmarks/|  |"
    exit 1
fi

# Resolve benchmark path (relative to script dir if not absolute)
if [ ! -f "$BENCHMARK" ]; then
    BENCHMARK="$SCRIPT_DIR/$BENCHMARK"
fi
if [ ! -f "$BENCHMARK" ]; then
    echo "Error: benchmark file not found: $1"
    exit 1
fi

NAME="$(basename "$BENCHMARK" .fl)"
BINARY="/tmp/flint-bench-${NAME}"

echo "============================================================"
echo "Benchmark: $NAME"
echo "Source:    $BENCHMARK"
echo "Project:   $PROJECT_ROOT"
echo "============================================================"

# Build the program
echo ""
echo "[1/2] Compiling with flintc..."
cargo run -q -p flintc -- "$BENCHMARK" -o "$BINARY" 2>&1 | grep -v "^warning:" | tail -5

if [ ! -f "$BINARY" ]; then
    echo "Error: compilation failed, no binary produced at $BINARY"
    exit 1
fi

echo "Binary: $BINARY"

# Run under valgrind callgrind to measure instructions
echo ""
echo "[2/2] Running under valgrind callgrind..."
OUTPUT="$(valgrind --tool=callgrind --collect-jumps=yes "$BINARY" 2>&1)" || true

# Extract Ir (instructions) from callgrind stderr output
# Format: "==PID== Events    : Ir" then "==PID== I   refs:      1,327"
IR="$(echo "$OUTPUT" | grep -E 'I\s+refs:' | awk '{print $NF}' | tr -d ',' | head -1)"
if [ -z "$IR" ]; then
    # Fallback: try to find Ir in callgrind output files
    CALLGRIND_FILE="$(ls -t callgrind.out.* 2>/dev/null | head -1)"
    if [ -n "$CALLGRIND_FILE" ]; then
        IR="$(grep -E '^\s*Ir\s+' "$CALLGRIND_FILE" | awk '{print $2}' | head -1)"
        rm -f "$CALLGRIND_FILE"
    fi
fi

# Extract program stdout (lines that look like program output, not valgrind)
PROGRAM_OUTPUT="$(echo "$OUTPUT" | grep -v -E '^\s*[0-9]+\s+|^\s*Ir\s|^\s*D1\s|^\s*LL\s|^\s*Bran\s|^\s*cong\s|^\s*\}|valgrind|Copyright|warning:|error:|Cannot|--command|--pid|--tool|^$' | head -20)"

echo ""
echo "============================================================"
echo "RESULTS: $NAME"
echo "============================================================"
if [ -n "$IR" ]; then
    echo "Instructions (Ir): $IR"
else
    echo "Instructions (Ir): N/A (could not parse from valgrind output)"
fi

echo ""
echo "Program output:"
echo "$PROGRAM_OUTPUT"
echo "============================================================"

# Clean up temp binary
rm -f "$BINARY"
