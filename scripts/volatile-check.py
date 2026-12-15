#!/usr/bin/env python3
"""The device address, spelled three times, agreeing.

One program may reach hardware through exactly one address, and three crates
have to hold that number: the checker refuses an address that is not on its
list, the runtime loads and stores the page the guest maps, and the loader
emulates the register the address names. The three carry no dependency on each
other, so nothing but a gate makes them agree, and a list that drifted would be a
program the checker refused reaching the loader as a page fault instead.

Exit codes
  0  every spelling of the address is the same number
  1  two spellings disagree, or one is missing
"""
import pathlib
import subprocess
import sys

D = pathlib.Path(__file__).resolve().parent.parent

# Where each crate spells the address, and what the line must look like.
SPELLINGS = {
    "flint-check": ("crates/flint-check/src/volatile.rs", "pub const DEVICE_ADDRESS: u64"),
    "flint-rt": ("crates/flint-rt/src/bridge.rs", "const DEVICE_ADDRESS: u64"),
    "flint-kvm": ("crates/flint-kvm/src/lib.rs", "pub const DEVICE_ADDRESS: u64"),
}


def value_in(lines):
    """The number a crate's constant holds, or None when it spells none."""
    for text in lines:
        stripped = text.strip()
        if "const DEVICE_ADDRESS: u64" in stripped:
            # The value follows the type, and the text ends in a semicolon.
            digits = stripped.split("u64", 1)[1].strip().lstrip("=").strip()
            digits = digits.rstrip(";").strip()
            if digits.startswith("0x"):
                return int(digits, 16)
            if digits.isdigit():
                return int(digits)
    return None


found = {}
bad = []
for crate, (path, _shape) in SPELLINGS.items():
    text = (D / path).read_text()
    number = value_in(text.splitlines())
    print(f"{crate:<12} {path:<40} {number if number is not None else 'no spelling'}")
    if number is None:
        bad.append(f"{crate} does not spell the device address")
        continue
    found[crate] = number

print()
if bad:
    for line in bad:
        print(f"FAIL {line}")
    print()
    print("A crate that does not spell the address cannot reach for the register")
    print("it is supposed to model.")
    sys.exit(1)

distinct = set(found.values())
if len(distinct) != 1:
    for crate, number in found.items():
        print(f"FAIL {crate} spells 0x{number:x}")
    print()
    print("Two spellings of one address are two registers, and a program the")
    print("checker refused would reach the loader as a page fault.")
    sys.exit(1)

address = found["flint-check"]
print(f"all three crates spell 0x{address:x}")
print("all checks pass")