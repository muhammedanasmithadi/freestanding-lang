//! Put a vcpu into 64-bit long mode over guest memory the loader mapped.
//!
//! The loader builds the page tables and the GDT it needs inside guest RAM,
//! below the area the driver links the image into, and hands the kernel the
//! segment and control register state that turns paging on. Nothing here
//! emulates a BIOS or a disk.

use crate::sys;

/// The guest physical address the page tables start at. The image the driver
/// links sits above this address, so the two never collide.
pub const PAGE_TABLE_BASE: u64 = 0x1000;
/// The first guest physical address the driver may link an image into.
pub const PAGE_TABLE_BYTES: u64 = 0x400000;

/// Where the PML4 sits, the top of the page table tree.
const PML4_BASE: u64 = PAGE_TABLE_BASE;
/// Where the page directory pointer sits.
const PDPT_BASE: u64 = PML4_BASE + 0x1000;
/// Where the page directory sits, the level that names 2 MiB pages.
const PD_BASE: u64 = PDPT_BASE + 0x1000;
/// Where the GDT sits.
const GDT_BASE: u64 = PD_BASE + 0x1000;

/// The code selector, the slot after the null descriptor.
pub const CODE_SELECTOR: u16 = 0x08;
/// The data selector.
pub const DATA_SELECTOR: u16 = 0x10;

/// A page table entry that is present, writable, and user readable.
const PTE_PRESENT_RW: u64 = 1 | 1 << 1 | 1 << 2;
/// The bit that makes a page directory entry name a 2 MiB page.
const PTE_HUGE: u64 = 1 << 7;

/// `CR0.PE`, protection enable.
const CR0_PE: u64 = 1 << 0;
/// `CR0.ET`, which the one extension every x86 CPU keeps.
const CR0_ET: u64 = 1 << 4;
/// `CR0.PG`, paging enable.
const CR0_PG: u64 = 1 << 31;
/// `CR4.PAE`, which long mode requires.
const CR4_PAE: u64 = 1 << 5;
/// `EFER.LME`, long mode enable.
const EFER_LME: u64 = 1 << 8;
/// `EFER.LMA`, long mode active, which KVM derives but accepts.
const EFER_LMA: u64 = 1 << 10;

/// The 8250 data register, where the guest writes a byte.
pub const SERIAL_DATA_PORT: u16 = 0x3f8;
/// The 8250 line status register, which the guest waits on.
pub const SERIAL_STATUS_PORT: u16 = 0x3fd;
/// The line status answer that says the transmitter is empty both ways.
pub const SERIAL_TRANSMIT_EMPTY: u8 = 0x60;
/// The port a write to which stops the guest with a status.
pub const EXIT_PORT: u16 = 0x501;
/// The answer every port read other than the serial status register gets.
pub const UNMAPPED_PORT_READ: u8 = 0xff;

/// Write the identity page tables into guest memory.
///
/// Every entry the tree names is present, writable, and readable, so the guest
/// can read and write the page tables themselves. Two MiB pages cover the whole
/// of the mapped memory, so no page table below the directory is needed.
pub fn write_page_tables(guest: &mut [u8], mapped_bytes: u64) -> Result<u64, String> {
    let mut at = |address: u64, value: u64| -> Result<(), String> {
        let at = usize::try_from(address).map_err(|_| {
            format!("the page table at 0x{address:x} is past what this machine addresses")
        })?;
        let end = at + 8;
        if end > guest.len() {
            return Err(format!(
                "the page table ends at 0x{end:x}, and the guest memory is 0x{:x} bytes",
                guest.len()
            ));
        }
        guest[at..end].copy_from_slice(&value.to_le_bytes());
        Ok(())
    };

    let entries = mapped_bytes / (2 * 1024 * 1024);
    if entries > 512 {
        return Err(format!(
            "{mapped_bytes} bytes need more directory entries than a page directory holds"
        ));
    }

    // One entry at the top level, pointing at the one directory pointer below.
    at(PML4_BASE, PDPT_BASE | PTE_PRESENT_RW)?;
    // One entry there, pointing at the one directory below that.
    at(PDPT_BASE, PD_BASE | PTE_PRESENT_RW)?;

    for index in 0..entries {
        let entry = index * (2 * 1024 * 1024);
        at(PD_BASE + index * 8, entry | PTE_HUGE | PTE_PRESENT_RW)?;
    }

    Ok(PML4_BASE)
}

/// One descriptor in the local GDT, as the eight bytes the CPU reads.
#[derive(Clone, Copy)]
struct Descriptor {
    /// The low sixteen bits of the limit.
    limit_low: u16,
    /// The low sixteen bits of the base, which is zero here.
    base_low: u16,
    /// The next eight bits of the base.
    base_mid: u8,
    /// The access byte, which carries present, privilege, code or data, and
    /// read or write.
    access: u8,
    /// The high four limit bits, the available bit, the long bit, the default
    /// size, and the granularity, which together cover a whole 4 GiB.
    flags: u8,
    /// The high eight bits of the base.
    base_high: u8,
}

impl Descriptor {
    /// The eight bytes the CPU loads when a segment register picks this slot.
    fn to_bytes(self) -> [u8; 8] {
        let mut bytes = [0u8; 8];
        bytes[0..2].copy_from_slice(&self.limit_low.to_le_bytes());
        bytes[2..4].copy_from_slice(&self.base_low.to_le_bytes());
        bytes[4] = self.base_mid;
        bytes[5] = self.access;
        bytes[6] = self.flags;
        bytes[7] = self.base_high;
        bytes
    }
}

/// The null descriptor, which every segment register may safely name.
const NULL_DESCRIPTOR: Descriptor = Descriptor {
    limit_low: 0,
    base_low: 0,
    base_mid: 0,
    access: 0,
    flags: 0,
    base_high: 0,
};

/// Write the GDT into guest memory and return where it starts.
///
/// The descriptor set is the minimum a long mode CPU needs: a null slot, a
/// 64-bit code slot, and a data slot. The selectors follow from the order.
pub fn write_gdt(guest: &mut [u8]) -> Result<u64, String> {
    let code = Descriptor {
        limit_low: 0xffff,
        base_low: 0,
        base_mid: 0,
        // Present, privilege zero, code, and readable, so the segment runs its
        // own bytes.
        access: 0x9b,
        // Granularity counts bytes, the long bit marks 64-bit, and the default
        // size is clear, which is what a 64-bit segment needs.
        flags: 0xaf,
        base_high: 0,
    };
    let data = Descriptor {
        limit_low: 0xffff,
        base_low: 0,
        base_mid: 0,
        // Present, privilege zero, data, and writable, so every data segment
        // reads and writes its bytes.
        access: 0x93,
        // Granularity counts bytes, the default size is 32 bits, and the long
        // bit is clear, which is what a 64-bit stack needs.
        flags: 0xcf,
        base_high: 0,
    };

    let mut bytes = Vec::new();
    for descriptor in [NULL_DESCRIPTOR, code, data] {
        bytes.extend_from_slice(&descriptor.to_bytes());
    }

    let at = usize::try_from(GDT_BASE)
        .map_err(|_| format!("the GDT at 0x{GDT_BASE:x} is past what this machine addresses"))?;
    let end = at + bytes.len();
    if end > guest.len() {
        return Err(format!(
            "the GDT ends at 0x{end:x}, and the guest memory is 0x{:x} bytes",
            guest.len()
        ));
    }
    guest[at..end].copy_from_slice(&bytes);
    Ok(GDT_BASE)
}

/// A segment register state every segment the loader owns shares.
///
/// Only the long bit and the type differ, and both come from the caller.
fn segment(selector: u16, ty: u8, long: u8, db: u8) -> sys::KvmSegment {
    sys::KvmSegment {
        base: 0,
        limit: 0xffff_ffff,
        selector,
        ty,
        present: 1,
        dpl: 0,
        db,
        s: 1,
        l: long,
        g: 1,
        avl: 0,
        unusable: 0,
        padding: 0,
    }
}

/// The segment register state that puts the vcpu in long mode.
///
/// Every data segment is loaded with the same base and limit, so an access
/// through any of them reaches the same linear address the code segment does.
pub fn sregs(cr3: u64, gdt_base: u64) -> sys::KvmSregs {
    let code = segment(CODE_SELECTOR, 0x9b, 1, 0);
    let data = segment(DATA_SELECTOR, 0x93, 0, 1);
    let empty = sys::KvmSegment {
        unusable: 1,
        ..sys::KvmSegment::default()
    };
    sys::KvmSregs {
        cs: code,
        ds: data,
        es: data,
        fs: data,
        gs: data,
        ss: data,
        tr: empty,
        ldt: empty,
        gdt: sys::KvmDtable {
            base: gdt_base,
            limit: 2 * 8 - 1,
            padding: [0; 3],
        },
        idt: sys::KvmDtable {
            base: 0,
            limit: 0,
            padding: [0; 3],
        },
        cr0: CR0_PE | CR0_ET | CR0_PG,
        cr2: 0,
        cr3,
        cr4: CR4_PAE,
        cr8: 0,
        efer: EFER_LME | EFER_LMA,
        apic_base: 0,
        interrupt_bitmap: [0; 4],
    }
}

/// The general register state that starts the image.
///
/// The entry point comes from the ELF header, and the stack starts at the top
/// of the mapped memory, rounded down so a call stays sixteen byte aligned.
pub fn regs(entry: u64, mapped_bytes: u64) -> sys::KvmRegs {
    let stack_top = mapped_bytes & !0xfu64;
    sys::KvmRegs {
        rax: 0,
        rbx: 0,
        rcx: 0,
        rdx: 0,
        rsi: 0,
        rdi: 0,
        rbp: 0,
        rsp: stack_top,
        r8: 0,
        r9: 0,
        r10: 0,
        r11: 0,
        r12: 0,
        r13: 0,
        r14: 0,
        r15: 0,
        rip: entry,
        // Bit 1 is always one, and interrupts stay off because nothing
        // delivers a vector.
        rflags: 1 << 1,
    }
}
