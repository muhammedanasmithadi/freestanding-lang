#!/usr/bin/env python3
"""Battle test 6: the printer over the whole corpus, and purity.

Three claims, each checked over every program in the corpus rather than over the
ones that happened to be written when the claim was made.

A canonical print reparses to itself. A printed program behaves the one it was
printed from. And an expression evaluated twice answers what it answered once,
because a program cannot carry state between two calls.
"""
import hashlib
import subprocess
import pathlib

D = pathlib.Path(__file__).resolve().parent.parent
CORPUS = sorted(D.glob("examples/**/*.fl"))
DRIVER = D / "target" / "debug" / "flintc"
B = D / "target" / "battle6"
B.mkdir(parents=True, exist_ok=True)

round_trip_fail = []
behaviour_fail = []
drift = []
purity_fail = []

print(f"corpus: {len(CORPUS)} programs\n")

for src in CORPUS:
    name = src.name
    rel = src.relative_to(D)
    # claim 1: print, reparse, print again
    r1 = subprocess.run([str(DRIVER), str(src), "--print"], capture_output=True,
                        stdin=subprocess.DEVNULL, timeout=120, cwd=str(D),
                        text=True)
    if r1.returncode != 0:
        drift.append((name, "first print failed", r1.stderr.strip()[:70]))
        continue
    p1 = src.with_name(".roundtrip.fl")
    p1.write_text(r1.stdout)
    r2 = subprocess.run([str(DRIVER), str(p1), "--print"], capture_output=True,
                        stdin=subprocess.DEVNULL, timeout=120, cwd=str(D),
                        text=True)
    if r2.returncode != 0 or r2.stdout != r1.stdout:
        round_trip_fail.append((name, "second print differs",
                                (r2.stderr or r2.stdout).strip()[:70]))
        continue

    # claim 2: the printed program answers what the original answered
    h1 = subprocess.run([str(DRIVER), str(src), "--run"], capture_output=True,
                        stdin=subprocess.DEVNULL, timeout=300, cwd=str(D),
                        text=True)
    h2 = subprocess.run([str(DRIVER), str(p1), "--run"], capture_output=True,
                        stdin=subprocess.DEVNULL, timeout=300, cwd=str(D),
                        text=True)
    # A diagnostic names the file it came from, and the printed copy has a
    # different name, so the paths are normalized away before the comparison.
    def norm(text, path):
        return text.replace(str(path), "X")
    if (h1.returncode, norm(h1.stdout, src)) != (h2.returncode, norm(h2.stdout, p1)):
        behaviour_fail.append((name, "behaviour differs", ""))
    # The copy lives beside the original so a relative use path resolves, and it
    # is removed before the next program, because a corpus is not a scratch dir.
    p1.unlink(missing_ok=True)

    # claim 3: the source is already canonical, so a format is a no-op
    f = subprocess.run([str(DRIVER), "--fmt-check", str(src)], capture_output=True,
                       stdin=subprocess.DEVNULL, timeout=120, cwd=str(D), text=True)
    if f.returncode != 0:
        drift.append((name, "not canonical", f.stderr.strip()[:70]))

print(f"round trip:  {len(CORPUS) - len(round_trip_fail)}/{len(CORPUS)} stable")
print(f"behaviour:   {len(CORPUS) - len(behaviour_fail)}/{len(CORPUS)} identical")
print(f"canonical:   {len(CORPUS) - len(drift)}/{len(CORPUS)} already canonical")
for name, why, detail in round_trip_fail + behaviour_fail + drift:
    print(f"  FAIL {name}: {why} {detail}")

# --- purity: the same expression, twice, in a loop and in recursion ---
PURITY = """
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }

fn build(n: int): int { return n * 3 + 7; }

fn twice(n: int, k: int): int {
  if (k == 0) { return 0; };
  let a = build(n);
  let b = build(n);
  if (a != b) { return 0 - 1; };
  return build(n) + twice(n, k - 1);
}

fn looped(n: int): int {
  let mut_acc = 0;
  for i in 0..3 {
    let a = build(n);
    let b = build(n);
    mut_acc = mut_acc + a;
  }
  return mut_acc;
}

fn main(): unit {
  let k = 3;
  let acc = twice(k, 200);
  flint_rt_put_i64(acc);
  nl();
  let l = looped(k);
  flint_rt_put_i64(l);
  nl();
}
main();
"""
# the language has no mutation, so the loop body reassigns by recursion instead
PURITY = """
fn flint_rt_put_byte(b: int): unit {}
fn flint_rt_put_i64(v: int): unit {}
fn flint_rt_put_str(s: string): unit {}
fn nl(): unit { flint_rt_put_byte(10); }

fn build(n: int): int { return n * 3 + 7; }

fn twice(n: int, k: int): int {
  if (k == 0) { return 0; };
  let a = build(n);
  let b = build(n);
  if (a != b) { return 0 - 1; };
  return build(n) + twice(n, k - 1);
}

fn looped(n: int, i: int, acc: int): int {
  if (i >= 50) { return acc; };
  let a = build(n);
  let b = build(n);
  if (a != b) { return 0 - 1; };
  return looped(n, i + 1, acc + a);
}

fn main(): unit {
  flint_rt_put_i64(twice(3, 200));
  nl();
  flint_rt_put_i64(looped(3, 0, 0));
  nl();
}
main();
"""
pp = B / "purity.fl"
pp.write_text(PURITY)
r = subprocess.run([str(DRIVER), str(pp), "--run"], capture_output=True,
                   stdin=subprocess.DEVNULL, timeout=300, cwd=str(D), text=True)
out = r.stdout.strip().split("\n")
want = [str((3 * 3 + 7) * 200), str((3 * 3 + 7) * 50)]
if r.returncode != 0 or out != want:
    purity_fail = [(r.returncode, out, want)]

print(f"\npurity:      {'ok' if not purity_fail else 'FAIL ' + str(purity_fail)}")

def main():
    bad = len(round_trip_fail) + len(behaviour_fail) + len(drift) + len(purity_fail)
    if bad:
        print(f"{bad} check(s) failed over the corpus")
        return 1
    print("every corpus program round trips, behaves, and reads canonically")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
