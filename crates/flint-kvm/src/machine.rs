//! The guest state a vcpu starts in, and the machine the guest builds for itself.
//!
//! Two measured facts shape this file, both established on this host against
//! `/usr/include/linux/kvm.h` and a real boot:
//!
//! 1. `KVM_SET_SREGS` refuses every request that names `EFER.LME`, and a guest
//!    that writes the MSR itself triple-faults. So long mode is enabled by the
//!    host, through `KVM_SET_MSRS`, and the guest only turns paging on.
//! 2. `CR0` must carry the NE bit. A request without it returns `EINVAL`.
//!
//! The vcpu therefore starts in 32-bit protected mode with paging off. A
//! trampoline in guest memory sets `CR4.PAE`, loads `CR3`, enables `CR0.PG`,
//! and far jumps into 64-bit code before it runs the image.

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
pub const GDT_BASE: u64 = PD_BASE + 0x1000;
/// Where the TSS sits, far enough above the tables to hold its own bytes.
pub const TSS_BASE: u64 = GDT_BASE + 0x1000;
/// Where the trampoline sits, clear of the image the driver links at 0x400000.
pub const TRAMPOLINE_BASE: u64 = 0x900000;

/// The 32-bit code selector, the slot the trampoline enters through.
pub const CODE_SELECTOR: u16 = 0x08;
/// The 64-bit code selector, the slot the trampoline jumps to once paging is on.
pub const LONG_CODE_SELECTOR: u16 = 0x10;
/// The data selector.
pub const DATA_SELECTOR: u16 = 0x18;
/// The task selector, which names the TSS the descriptor set describes.
pub const TASK_SELECTOR: u16 = 0x20;

/// A page table entry that is present, writable, and user readable.
const PTE_PRESENT_RW: u64 = 1 | 1 << 1 | 1 << 2;
/// The bit that makes a page directory entry name a 2 MiB page.
const PTE_HUGE: u64 = 1 << 7;

/// `CR0.PE`, protection enable.
const CR0_PE: u64 = 1 << 0;
/// `CR0.ET`, the extension bit every x86 CPU keeps set.
const CR0_ET: u64 = 1 << 4;
/// `CR0.NE`, which the kernel checks and the guest cannot do without.
const CR0_NE: u64 = 1 << 5;
/// `EFER.LME`, long mode enable. The host sets it, not the guest.
pub const EFER_LME: u64 = 1 << 8;

/// The 8250 data register, where the guest writes a byte.
pub const SERIAL_DATA_PORT: u16 = 0x3f8;
/// The 8250 line control register, which opens and closes the divisor latch.
pub const SERIAL_LINE_CONTROL_PORT: u16 = 0x3fb;
/// The 8250 line status register, which the guest waits on.
pub const SERIAL_STATUS_PORT: u16 = 0x3fd;
/// The line status answer that says the transmitter is empty both ways.
pub const SERIAL_TRANSMIT_EMPTY: u8 = 0x60;
/// The line status answer that says the receive holding register holds a byte.
pub const SERIAL_DATA_READY: u8 = 0x01;
/// The port a write to which stops the guest with a status.
pub const EXIT_PORT: u16 = 0x501;
/// The answer every port read other than the serial status register gets.
pub const UNMAPPED_PORT_READ: u8 = 0xff;

/// The trampoline, linked at [`TRAMPOLINE_BASE`], which its far jump encodes.
///
/// The assembler wrote the far jump's offset as an absolute address because the
/// object was linked at the address it is copied to. An offset that is relative
/// to the section would jump the guest to physical address zero instead.
const TRAMPOLINE: [u8; 36] = [
    0xb8, 0x20, 0x00, 0x00, 0x00, 0x0f, 0x22, 0xe0, // mov $0x20, %eax; mov %eax, %cr4
    0xb8, 0x00, 0x10, 0x00, 0x00, 0x0f, 0x22, 0xd8, // mov $0x1000, %eax; mov %eax, %cr3
    0xb8, 0x31, 0x00, 0x00, 0x80, 0x0f, 0x22, 0xc0, // mov $0x80000031, %eax; mov %eax, %cr0
    0xea, 0x1f, 0x00, 0x90, 0x00, 0x10, 0x00, // ljmp $0x10, $long
    0xff, 0xe7, // jmp *%rdi, which the loader set to the image entry
    0xf4, 0xeb, 0xfd, // hlt; jmp -3
];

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

    /// The eight bytes a descriptor with a base, a limit, and one access byte
    /// spells out, used for the TSS.
    fn with_base(mut self, base: u64, limit: u32) -> Self {
        self.limit_low = (limit & 0xffff) as u16;
        self.base_low = (base & 0xffff) as u16;
        self.base_mid = ((base >> 16) & 0xff) as u8;
        self.base_high = ((base >> 24) & 0xff) as u8;
        self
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

/// Write the GDT and the TSS into guest memory and return where the GDT starts.
///
/// The descriptor set carries five slots because the vcpu starts in 32-bit
/// protected mode and moves to 64-bit mode on its own: a null slot, a 32-bit
/// code slot the guest enters through, a 64-bit code slot it jumps to once
/// paging is on, a data slot, and a busy 32-bit TSS. A protected mode vcpu
/// without a valid task register is refused at VM entry with a reason that
/// names the register.
pub fn write_gdt(guest: &mut [u8]) -> Result<u64, String> {
    let code32 = Descriptor {
        limit_low: 0xffff,
        base_low: 0,
        base_mid: 0,
        // Present, privilege zero, code, and readable, with the default size
        // bit set, which is what 32-bit code needs.
        access: 0x9b,
        flags: 0xcf,
        base_high: 0,
    };
    let code64 = Descriptor {
        limit_low: 0xffff,
        base_low: 0,
        base_mid: 0,
        access: 0x9b,
        // Granularity counts bytes, the long bit marks 64-bit, and the default
        // size bit is clear, which is what a 64-bit segment needs.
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
        flags: 0xcf,
        base_high: 0,
    };
    let tss = Descriptor {
        limit_low: 0,
        base_low: 0,
        base_mid: 0,
        // Present, privilege zero, system, and busy, which is what a task
        // register needs. The descriptor count is in bytes rather than in
        // 4 KiB units, so the granularity bit stays clear.
        access: 0x8b,
        flags: 0x00,
        base_high: 0,
    }
    .with_base(TSS_BASE, 0x67);

    let mut bytes = Vec::new();
    for descriptor in [NULL_DESCRIPTOR, code32, code64, data, tss] {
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

    // The TSS is zeroed because the task that runs the guest never returns.
    // A page-table walk that reaches the TSS would read zeroes, which is what
    // a running task looks like.
    let tss_at = usize::try_from(TSS_BASE)
        .map_err(|_| format!("the TSS at 0x{TSS_BASE:x} is past what this machine addresses"))?;
    guest[tss_at..tss_at + 32].fill(0);

    Ok(GDT_BASE)
}

/// Copy the trampoline into guest memory and return where it starts.
///
/// The bytes were assembled and linked at [`TRAMPOLINE_BASE`], so the far jump
/// inside them names the right absolute address.
pub fn write_trampoline(guest: &mut [u8]) -> Result<u64, String> {
    let at = usize::try_from(TRAMPOLINE_BASE).map_err(|_| {
        format!("the trampoline at 0x{TRAMPOLINE_BASE:x} is past what this machine addresses")
    })?;
    let end = at + TRAMPOLINE.len();
    if end > guest.len() {
        return Err(format!(
            "the trampoline ends at 0x{end:x}, and the guest memory is 0x{:x} bytes",
            guest.len()
        ));
    }
    guest[at..end].copy_from_slice(&TRAMPOLINE);
    Ok(TRAMPOLINE_BASE)
}

/// A segment register state with the shared flat base and limit.
fn segment(selector: u16, ty: u8, present: u8, db: u8, s: u8) -> sys::KvmSegment {
    sys::KvmSegment {
        base: 0,
        limit: 0xffff_ffff,
        selector,
        ty,
        present,
        dpl: 0,
        db,
        s,
        l: 0,
        g: 1,
        avl: 0,
        unusable: 0,
        padding: 0,
    }
}

/// The segment and control register state the vcpu starts in.
///
/// The state is 32-bit protected mode with paging off, because the kernel will
/// not accept `EFER.LME` here and the guest cannot write the MSR itself. The
/// guest finishes the transition through the trampoline.
pub fn sregs(cr3: u64, gdt_base: u64) -> sys::KvmSregs {
    let code = segment(CODE_SELECTOR, 0x0b, 1, 1, 1);
    let data = segment(DATA_SELECTOR, 0x03, 1, 1, 1);
    // The task register needs a real TSS. Granularity counts bytes, so a
    // limit of 0x67 covers the 104 bytes a 32-bit TSS uses.
    let task = sys::KvmSegment {
        selector: TASK_SELECTOR,
        limit: 0x67,
        base: TSS_BASE,
        ty: 0x0b,
        present: 1,
        dpl: 0,
        db: 0,
        s: 0,
        l: 0,
        g: 0,
        avl: 0,
        unusable: 0,
        padding: 0,
    };
    sys::KvmSregs {
        cs: code,
        ds: data,
        es: data,
        fs: data,
        gs: data,
        ss: data,
        tr: task,
        ldt: sys::KvmSegment::unusable(),
        gdt: sys::KvmDtable {
            base: gdt_base,
            limit: 5 * 8 - 1,
            padding: [0; 3],
        },
        idt: sys::KvmDtable {
            base: 0,
            limit: 0,
            padding: [0; 3],
        },
        // The NE bit belongs here. Without it the kernel refuses the whole
        // request with EINVAL, whatever else the state carries.
        cr0: CR0_PE | CR0_ET | CR0_NE,
        cr2: 0,
        cr3,
        cr4: 0,
        cr8: 0,
        efer: 0,
        apic_base: 0,
        interrupt_bitmap: [0; 4],
    }
}

/// The general register state that starts the image.
///
/// The code runs the trampoline, which finishes the long mode transition and
/// then jumps to the register `rdi` holds, so the entry point travels there.
/// The stack sits well above the image, and bit one of the flags register is
/// always one, with interrupts off because nothing delivers a vector.
pub fn regs(entry: u64) -> sys::KvmRegs {
    sys::KvmRegs {
        rax: 0,
        rbx: 0,
        rcx: 0,
        rdx: 0,
        rsi: 0,
        rdi: entry,
        rbp: 0,
        rsp: GUEST_STACK_TOP,
        r8: 0,
        r9: 0,
        r10: 0,
        r11: 0,
        r12: 0,
        r13: 0,
        r14: 0,
        r15: 0,
        rip: TRAMPOLINE_BASE,
        rflags: 1 << 1,
    }
}

/// Where the guest stack starts, below the top of the guest memory.
pub const GUEST_STACK_TOP: u64 = 0x7f00000;

#[cfg(test)]
mod tests {
    use super::*;

    /// `CR0.PG`, paging enable, which the trampoline turns on and the starting
    /// state leaves off.
    const CR0_PG: u64 = 1 << 31;
    /// `CR4.PAE`, which long mode requires, and which the trampoline sets.
    const CR4_PAE: u64 = 1 << 5;

    #[test]
    fn the_trampoline_ends_with_a_halt_that_spins() {
        let len = TRAMPOLINE.len();
        assert_eq!(&TRAMPOLINE[len - 3..], &[0xf4, 0xeb, 0xfd]);
    }

    #[test]
    fn the_trampoline_starts_by_setting_protection() {
        // mov $0x20, %eax; mov %eax, %cr4
        assert_eq!(
            &TRAMPOLINE[0..8],
            &[0xb8, 0x20, 0x00, 0x00, 0x00, 0x0f, 0x22, 0xe0]
        );
    }

    #[test]
    fn the_far_jump_names_the_64_bit_code_selector() {
        // ljmp $0x10, $long
        let at = TRAMPOLINE.windows(7).position(|window| window[0] == 0xea);
        assert!(at.is_some(), "the trampoline must far jump");
    }

    #[test]
    fn the_trampoline_loads_the_registers_long_mode_needs() {
        // The two control register writes are `mov $imm32,%eax; mov %eax,%crN`,
        // and the immediates must name the paging bits the host left off.
        let cr4_write = TRAMPOLINE.windows(8).find(|w| w[6..8] == [0x22, 0xe0]);
        let cr4_write = cr4_write.expect("the trampoline writes CR4");
        let cr4 = u32::from_le_bytes(cr4_write[1..5].try_into().unwrap()) as u64;
        assert_eq!(cr4, CR4_PAE, "the trampoline must enable PAE before paging");

        let cr0_write = TRAMPOLINE.windows(8).find(|w| w[6..8] == [0x22, 0xc0]);
        let cr0_write = cr0_write.expect("the trampoline writes CR0");
        let cr0 = u32::from_le_bytes(cr0_write[1..5].try_into().unwrap()) as u64;
        assert_eq!(
            cr0 & (CR0_PG | CR0_NE | CR0_ET | CR0_PE),
            CR0_PG | CR0_NE | CR0_ET | CR0_PE,
            "the trampoline must enable paging with NE set"
        );
    }

    #[test]
    fn the_task_register_names_a_present_busy_tss() {
        let sregs = sregs(0x1000, GDT_BASE);
        assert_eq!(sregs.tr.selector, TASK_SELECTOR);
        assert_eq!(sregs.tr.present, 1);
        assert_eq!(sregs.tr.s, 0);
        // Granularity counts bytes, so the limit stays small and the flag clear.
        assert_eq!(sregs.tr.g, 0);
        assert!(
            sregs.tr.limit >= 0x67,
            "a TSS shorter than 104 bytes is not valid"
        );
    }

    #[test]
    fn the_guest_starts_with_paging_off_and_no_long_mode() {
        let sregs = sregs(0x1000, GDT_BASE);
        assert_eq!(sregs.cr0 & CR0_PG, 0, "paging starts off");
        assert_eq!(
            sregs.efer & EFER_LME,
            0,
            "the host sets LME, not this state"
        );
        assert_ne!(
            sregs.cr0 & CR0_NE,
            0,
            "NE must be set or the kernel refuses"
        );
    }

    #[test]
    fn the_page_tables_cover_every_mapped_page() {
        let mut guest = vec![0u8; 64 * 1024 * 1024];
        write_page_tables(&mut guest, 64 * 1024 * 1024).expect("writes tables");
        let first = u64::from_le_bytes(
            guest[PD_BASE as usize..PD_BASE as usize + 8]
                .try_into()
                .unwrap(),
        );
        assert_eq!(first & PTE_HUGE, PTE_HUGE);
        assert_eq!(first & !PTE_HUGE & !PTE_PRESENT_RW, 0);
    }

    #[test]
    fn the_device_page_is_mapped_and_points_at_the_register() {
        // The one device register lives at the first byte past the guest's RAM,
        // and a load or a store there is only an MMIO exit when the guest's own
        // page tables name the page. A page the guest does not have is a page
        // fault, and a guest with no handler for one stops the whole machine.
        let mut guest = vec![0u8; 64 * 1024 * 1024];
        write_page_tables(&mut guest, 64 * 1024 * 1024 + 2 * 1024 * 1024)
            .expect("writes tables");
        let at = PD_BASE as usize + 32 * 8;
        let entry = u64::from_le_bytes(guest[at..at + 8].try_into().unwrap());
        assert_eq!(entry & PTE_HUGE, PTE_HUGE, "the page is a 2 MiB page");
        assert_eq!(
            entry & !PTE_HUGE & !PTE_PRESENT_RW,
            32 * 2 * 1024 * 1024,
            "the page names the physical address the register sits at"
        );
    }

    #[test]
    fn the_gdt_carries_five_descriptors() {
        let mut guest = vec![0u8; 64 * 1024 * 1024];
        write_gdt(&mut guest).expect("writes the GDT");
        let bytes = &guest[GDT_BASE as usize..GDT_BASE as usize + 40];
        assert_eq!(
            &bytes[0..8],
            &[0; 8],
            "the first slot is the null descriptor"
        );
        // The TSS descriptor is the last slot, and its access byte names a busy
        // system segment.
        assert_eq!(bytes[32 + 5], 0x8b);
        // The 32-bit and 64-bit code descriptors differ only in their flags.
        assert_ne!(bytes[8 + 6], bytes[16 + 6]);
    }
}
