//! The address a program may name when it reaches for a device register.
//!
//! One address, and the list is closed. The address is the first byte past guest
//! RAM, so a load or a store there reaches the kernel as an MMIO exit rather
//! than a memory access, which is what lets the loader emulate the register
//! instead of handing the guest a page it cannot read.
//!
//! The number is duplicated in the two other crates that need it, for the same
//! reason the bridge table is: `flint-rt` and `flint-kvm` carry no dependency
//! on this one, and a shared module that three crates cannot all reach is a
//! module that would drift. `scripts/volatile-check.py` says the three agree.

/// The one device register a program may name: the first byte past the guest's
/// RAM.
///
/// The guest maps 64 MiB of RAM, so this address is the first one that is not a
/// byte the guest owns. A register there is a device, and a byte in RAM is a
/// value, and the boundary between them is the whole reason the list exists.
pub const DEVICE_ADDRESS: u64 = 0x4000000;

/// Whether `address` is one the compiler approved.
pub fn approved(address: u64) -> bool {
    address == DEVICE_ADDRESS
}