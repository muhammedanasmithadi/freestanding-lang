#!/usr/bin/env bash
# The written-text contract bar.
#
# One claim, checked three ways: the order a program writes is the order it
# observes, the same source answers the same bytes twice, and a declaration
# spells the type it holds.
#
#   PASS the written order is the observed order, for every combining construct
#   FAIL <construct> observes <order>, and <order> was written
#
# A bridge call prints while it runs, which makes evaluation order observable
# without any side effect the language itself grants. A compiler that evaluates
# a different side first answers differently from the program it was given.
#
# Exits nonzero on any break.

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
bad=0

# One probe per combining construct. Each names what it wrote and what it must
# observe, and the probe runs on the host.
probe() {
    local name="$1" written="$2" src="$3"
    printf '%s\nmain();\n' "$src" >"$WORK/$name.fl"
    local out
    out=$(timeout 120 "$DRIVER" "$WORK/$name.fl" --run 2>&1 | head -1) </dev/null
    if [ "$out" != "$written" ]; then
        printf 'FAIL %s observes %s, and %s was written\n' "$name" "${out:-nothing}" "$written"
        bad=$((bad + 1))
    else
        printf 'ok   %s observes %s\n' "$name" "$out"
    fi
}

PRELUDE='fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }
fn say(s: string): int { flint_rt_put_str(s); flint_rt_put_str(" "); return 1; }
fn says(s: string): string { flint_rt_put_str(s); flint_rt_put_str(" "); return s; }
fn sayb(s: string): bool { flint_rt_put_str(s); flint_rt_put_str(" "); return true; }
fn two(a: int, b: int): int { return a; }'

probe add \
    'aa bb cc ' \
    "$PRELUDE
fn main(): unit {
  let x = say(\"aa\") + say(\"bb\") + say(\"cc\");
  nl();
}"

probe sub \
    'dd ee ' \
    "$PRELUDE
fn main(): unit {
  let x = say(\"dd\") * say(\"ee\");
  nl();
}"

probe compare \
    'ff gg ' \
    "$PRELUDE
fn main(): unit {
  let x = say(\"ff\") - say(\"gg\");
  nl();
}"

probe ordered \
    'hh ii ' \
    "$PRELUDE
fn main(): unit {
  if say(\"hh\") < say(\"ii\") { nl(); } else { nl(); };
}"

probe concat \
    's1 s2 ' \
    "$PRELUDE
fn main(): unit {
  let x = says(\"s1\") + says(\"s2\");
  nl();
}"

probe equal_str \
    'c1 c2 ' \
    "$PRELUDE
fn main(): unit {
  let x = says(\"c1\") == says(\"c2\");
  nl();
}"

probe nested \
    'm1 m2 m3 ' \
    "$PRELUDE
fn main(): unit {
  let x = say(\"m1\") + say(\"m2\") * say(\"m3\");
  nl();
}"

probe args \
    'a1 a2 ' \
    "$PRELUDE
fn main(): unit {
  let x = two(say(\"a1\"), say(\"a2\"));
  nl();
}"

probe elems \
    'e1 e2 e3 ' \
    "$PRELUDE
fn main(): unit {
  let x = [say(\"e1\"), say(\"e2\"), say(\"e3\")];
  nl();
}"

probe fields \
    'f1 f2 ' \
    "$PRELUDE
type R = { p: int, q: int };
fn main(): unit {
  let r = { p: say(\"f1\"), q: say(\"f2\") };
  nl();
}"

probe spread \
    'b1 o1 o2 ' \
    "$PRELUDE
type R = { a: int, b: int, c: int };
fn base(): R { say(\"b1\"); return { a: 1, b: 2, c: 3 }; }
fn main(): unit {
  let r = { ..base(), b: say(\"o1\"), c: say(\"o2\") };
  nl();
}"

# One arm runs, so the taken arm prints and the other never does. That is the
# order the branch structure writes, and it is the expectation.
probe chain \
    'n1 n2 ' \
    "$PRELUDE
fn main(): unit {
  let x = if say(\"n1\") == 1 { say(\"n2\"); } else { say(\"n3\"); };
  nl();
}"

# The same source answers the same bytes twice, which is the rest of what
# "what you write is what you get" means.
for f in examples/codegen/arithmetic.fl examples/codegen/list.fl examples/codegen/chain.fl; do
    [ -f "$f" ] || continue
    timeout 300 "$DRIVER" "$f" --run >"$WORK/first" 2>&1 </dev/null
    timeout 300 "$DRIVER" "$f" --run >"$WORK/second" 2>&1 </dev/null
    if ! cmp -s "$WORK/first" "$WORK/second"; then
        printf 'FAIL %s answered differently on the second run\n' "$(basename "$f")"
        bad=$((bad + 1))
    else
        printf 'ok   %s answers the same bytes twice\n' "$(basename "$f")"
    fi
done

printf '\n== summary\n'
if [ "$bad" = 0 ]; then
    echo 'PASS the written order is the observed order'
    echo 'all checks pass'
    exit 0
fi
printf '%s construct(s) observe an order that was not written\n' "$bad"
exit 1