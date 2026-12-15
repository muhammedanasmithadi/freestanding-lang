#!/usr/bin/env bash
# Every gate, one at a time, each reported by its own name.
#
#   scripts/all-gates.sh                    run all 32 gates
#   scripts/all-gates.sh boot-check.sh ...  run only the named gates
#   scripts/all-gates.sh --list             print the gates and run nothing
#
# The list is read from disk rather than written here: the gates are
# `scripts/*-check.py` and `scripts/*-check.sh`, the same pair of globs
# `docs-check.py` counts and the README names. A gate committed tomorrow is run
# tomorrow instead of waiting for someone to remember this file.
#
# The gates share one repository and one target directory, so they run one at a
# time. Several of them build into `target/`, and `scheduler-check.sh` writes its
# build log to a fixed path outside any temp directory, so two runs at once would
# talk over each other. The corpus, fuzz and port gates do the most work in the
# suite, and a run that starts with an unbuilt workspace pays a build first.
#
# Exit codes
#   0  no gate failed. Gates that could not run here are reported as skips.
#   1  a gate failed, or the repository root could not be resolved.
#
# `--list` prints the gates and runs none of them. It exits 0, because it did
# what was asked; a list is not a run and must not read as one.
#
# A gate that answers 2 is neither a pass nor a failure. Those gates say so
# themselves: 2 means this machine cannot run the gate -- `/dev/kvm` is absent, a
# tool is not on PATH, the TypeScript original lives in a sibling repository that
# is not on this disk. Counting a 2 as a pass would let "32 gates pass" be true on
# a machine that ran 20 of them, so the summary carries three counts and a skip
# is never read as a pass. A skip does not fail the run; a failure does.
#
# Each gate is invoked through its interpreter rather than executed directly, so
# a gate without a shebang, or without its executable bit, still runs. Nothing
# about a gate is changed to make that work.

set -uo pipefail

cd "$(dirname "$0")/.." || {
    printf 'all-gates.sh: cannot reach the repository root from %s\n' "$0" >&2
    exit 1
}

if [ ! -d scripts ]; then
    printf 'all-gates.sh: %s is not the repository root\n' "$PWD" >&2
    exit 1
fi

usage() {
    printf '%s\n' \
        "usage: all-gates.sh [--list] [gate ...]" \
        "" \
        "  no argument    run every scripts/*-check.py and scripts/*-check.sh" \
        "  gate ...       run only the named gates, by name or by path" \
        "  --list         print the gates and run none of them" \
        "  --help         this text"
}

list_only=0
want=()
while [ "$#" -gt 0 ]; do
    case "$1" in
        --list|-l) list_only=1 ;;
        --help|-h) usage; exit 0 ;;
        -*) printf 'all-gates.sh: no such option: %s\n' "$1" >&2; usage >&2; exit 1 ;;
        *) want+=("$1") ;;
    esac
    shift
done

# The 32, in one sorted list, `.py` and `.sh` interleaved by name.
mapfile -t gates < <(printf '%s\n' scripts/*-check.py scripts/*-check.sh | LC_ALL=C sort)

if [ "${#gates[@]}" -eq 0 ] || [ ! -e "${gates[0]}" ]; then
    printf 'all-gates.sh: no scripts/*-check.py or scripts/*-check.sh in %s\n' "$PWD" >&2
    exit 1
fi

if [ "${#want[@]}" -gt 0 ]; then
    chosen=()
    for name in "${want[@]}"; do
        # A name may be given as `boot-check.sh` or as `scripts/boot-check.sh`.
        match=""
        for gate in "${gates[@]}"; do
            if [ "$gate" = "$name" ] || [ "$(basename "$gate")" = "$name" ]; then
                match="$gate"
                break
            fi
        done
        if [ -z "$match" ]; then
            printf 'all-gates.sh: %s is not one of the %d gates\n' "$name" "${#gates[@]}" >&2
            exit 1
        fi
        chosen+=("$match")
    done
    gates=("${chosen[@]}")
fi

if [ "$list_only" -ne 0 ]; then
    printf '%d gate(s) in %s\n' "${#gates[@]}" "$PWD"
    for gate in "${gates[@]}"; do printf '  %s\n' "$gate"; done
    exit 0
fi

# The environment is passed through untouched: `FLINT_FUZZ_STATEMENTS` and its
# sibling widen the fuzzer, and a runner that filtered them would make the
# numbers on the summary line mean something other than what was run.
LOG=$(mktemp -d "${TMPDIR:-/tmp}/all-gates.XXXXXX") || {
    printf 'all-gates.sh: cannot create a log directory in %s\n' "${TMPDIR:-/tmp}" >&2
    exit 1
}

printf '%d gate(s), one at a time, logs in %s\n' "${#gates[@]}" "$LOG"
printf '%-38s %s\n' "gate" "result"

pass=0
fail=0
skip=0
failed_names=()
skipped_names=()

run_one() {
    gate="$1"
    log="$LOG/$(basename "$gate").log"

    # A `.py` gate is run by `python3` and a `.sh` gate by `bash`. Neither needs
    # a shebang or an executable bit to answer, and the answer is the exit code.
    case "$gate" in
        *.py) set -- python3 "$gate" ;;
        *)    set -- bash "$gate" ;;
    esac

    start=$(date +%s)
    "$@" >"$log" 2>&1
    code=$?
    elapsed=$(( $(date +%s) - start ))

    case "$code" in
        0) printf 'PASS %-34s %4ds\n' "$gate" "$elapsed"; pass=$((pass + 1)) ;;
        1) printf 'FAIL %-34s %4ds\n' "$gate" "$elapsed"; fail=$((fail + 1))
           failed_names+=("$gate") ;;
        2) printf 'SKIP %-34s %4ds\n' "$gate" "$elapsed"; skip=$((skip + 1))
           skipped_names+=("$gate")
           # The gate's own last words say which machine it wanted. They are
           # printed because a skip is the one result a number cannot carry:
           # `battle-check.sh` skips the guest half when no guest can run, and
           # `matrix-check.sh` answers 2 when a probe would not build, which is
           # not the same reason and must not be read as the same one.
           tail -n 4 "$log" | sed 's/^/     | /' ;;
        *) printf 'FAIL %-34s %4ds\n' "$gate" "$elapsed"; fail=$((fail + 1))
           failed_names+=("$gate")
           printf '     exited %s, which is neither a pass nor a skip\n' "$code" ;;
    esac

    # A failure is printed here because the reader is here. The whole log stays
    # in the log directory for the ones that need more than the tail.
    if [ "$code" != 0 ] && [ "$code" != 2 ]; then
        tail -n 25 "$log" | sed 's/^/     | /'
    fi
}

for gate in "${gates[@]}"; do
    run_one "$gate"
done

printf '\ngates: pass=%d fail=%d skip=%d\n' "$pass" "$fail" "$skip"
printf 'ran %d of %d gate(s) found in scripts/\n' "$((pass + fail))" "${#gates[@]}"

if [ "${#skipped_names[@]}" -gt 0 ]; then
    printf '\nskipped, so this machine did not check them:\n'
    for name in "${skipped_names[@]}"; do printf '  %s\n' "$name"; done
fi

if [ "${#failed_names[@]}" -gt 0 ]; then
    printf '\nfailed:\n'
    for name in "${failed_names[@]}"; do printf '  %s  (log: %s)\n' "$name" "$LOG/$(basename "$name").log"; done
fi

if [ "$fail" -gt 0 ]; then
    exit 1
fi
exit 0
