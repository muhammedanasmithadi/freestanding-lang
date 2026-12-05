"""The scheduler's reference, and the gate that holds the port to it.

A program worth running needs an answer it must produce, and the answer is
computed here rather than typed into an expectation file: the trace is a
specification of the scheduler's behaviour, and a gate that stores the answer
rather than deriving it from the same rule proves the file still holds rather
than that the program is right.

The rule, stated once:

  a producer offers one unit every fifth turn
  a consumer adds what it is offered to its running total
  a watchdog resets its gap when work happens and counts it otherwise
  a reporter asks for a trace every REPORT_EVERY turns
  a trace shows the turn number, what was offered, the total, and the gap

Three machines run it: this reference, the host, and bare KVM. A disagreement is
a program that is wrong, not a test that needs updating.
"""
import pathlib
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent
DRIVER = D / "target" / "debug" / "flintc"
GUEST = D / "target" / "debug" / "flint-kvm"
SOURCE = D / "examples" / "bare" / "scheduler.fl"
ARCHIVE = D / "target" / "x86_64-unknown-none" / "release" / "libflint_rt.a"

def configuration():
    """The two numbers and the task count, read out of the program.

    A reference that carries its own constants drifts from the program the
    moment the schedule changes, and a drift that agrees is the worst kind: the
    gate passes and the rule it checks is not the rule the program runs.
    """
    import re

    text = SOURCE.read_text()
    turns = int(re.search(r"let TURNS = (\d+);", text).group(1))
    every = int(re.search(r"let REPORT_EVERY = (\d+);", text).group(1))
    tasks = len(re.findall(r'\{ name: "', text))
    return turns, every, tasks


TURNS, REPORT_EVERY, TASK_COUNT = configuration()


def reference():
    lines = [f"tasks {TASK_COUNT} turns {TURNS}"]
    total = 0
    gap = 0
    for at in range(TURNS):
        offered = 1 if at % 5 == 0 else 0
        total += offered
        gap = 0 if offered == 1 else gap + 1
        if at % REPORT_EVERY == 0:
            lines.append(
                f"turn {at + 1} producer={offered} consumer={total} watchdog_gap={gap}"
            )
    return "\n".join(lines) + "\n"


def host():
    r = subprocess.run(
        [str(DRIVER), str(SOURCE), "--run"],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=300,
        cwd=str(D),
        text=True,
    )
    if r.returncode != 0:
        return None, r.stdout + r.stderr
    return r.stdout, ""


def guest(work: pathlib.Path):
    image = work / "scheduler.elf"
    asm = work / "scheduler.s"
    obj = work / "scheduler.o"
    for step, command in (
        ("lower", [str(DRIVER), "--emit", str(SOURCE), "-o", str(asm)]),
        ("assemble", ["as", "--64", str(asm), "-o", str(obj)]),
        (
            "link",
            ["ld", "-e", "_start", "--static", "-o", str(image), str(obj), str(ARCHIVE)],
        ),
    ):
        done = subprocess.run(command, capture_output=True, timeout=300, text=True)
        if done.returncode != 0:
            return None, f"{step} failed: {(done.stderr or done.stdout).strip()[:80]}"
    r = subprocess.run(
        [str(GUEST), str(image)],
        capture_output=True,
        stdin=subprocess.DEVNULL,
        timeout=300,
        text=True,
    )
    return r.stdout, ""


def main() -> int:
    want = reference()
    print(f"reference  : {len(want.splitlines())} lines")
    got_host, host_err = host()
    if got_host is None:
        print(f"FAIL the host run refused: {host_err.strip()[:90]}")
        return 1
    got_guest, guest_err = guest(D / "target" / "scheduler")
    if got_guest is None:
        print(f"FAIL the guest did not build: {guest_err.strip()[:90]}")
        return 1

    clean = True
    if got_host != want:
        clean = False
        print("FAIL the host disagrees with the reference")
        for a, b in zip(want.splitlines(), got_host.splitlines()):
            if a != b:
                print(f"     want {a!r}")
                print(f"     have {b!r}")
        extra = len(got_host.splitlines()) - len(want.splitlines())
        if extra:
            print(f"     and {extra} more lines")
    else:
        print("PASS the host agrees with the reference")

    if got_guest != want:
        clean = False
        print("FAIL the guest disagrees with the reference")
        for a, b in zip(want.splitlines(), got_guest.splitlines()):
            if a != b:
                print(f"     want {a!r}")
                print(f"     have {b!r}")
    else:
        print("PASS the machine with no OS agrees with the reference")

    print(f"\n{'both machines hold the rule' if clean else 'a machine is wrong'}")
    return 0 if clean else 1


if __name__ == "__main__":
    raise SystemExit(main())