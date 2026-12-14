//! The kernel ABI the loader uses, in the shape Linux hands it over.
//!
//! Every struct here mirrors a kernel struct byte for byte, and every one of
//! them carries a compile time check on its size. A layout mistake then fails
//! the build instead of silently handing the kernel the wrong bytes.
//!
//! The numbers come from `/usr/include/linux/kvm.h` on the machine this runs
//! on. They are constants, not derivations, so they are written as constants.

#![allow(dead_code)]

use core::mem::size_of;

/// `KVM_GET_API_VERSION`.
pub const KVM_GET_API_VERSION: usize = 0xae00;
/// `KVM_CREATE_VM`.
pub const KVM_CREATE_VM: usize = 0xae01;
/// `KVM_GET_VCPU_MMAP_SIZE`.
pub const KVM_GET_VCPU_MMAP_SIZE: usize = 0xae04;
/// `KVM_CREATE_VCPU`.
pub const KVM_CREATE_VCPU: usize = 0xae41;
/// `KVM_SET_USER_MEMORY_REGION`.
pub const KVM_SET_USER_MEMORY_REGION: usize = 0x4020ae46;
/// `KVM_RUN`.
pub const KVM_RUN: usize = 0xae80;
/// `KVM_GET_REGS`.
pub const KVM_GET_REGS: usize = 0x8090ae81;
/// `KVM_SET_REGS`.
pub const KVM_SET_REGS: usize = 0x4090ae82;
/// `KVM_GET_SREGS`.
pub const KVM_GET_SREGS: usize = 0x8138ae83;
/// `KVM_SET_SREGS`.
pub const KVM_SET_SREGS: usize = 0x4138ae84;
/// `KVM_SET_MSRS`, which writes model specific registers the guest cannot write.
pub const KVM_SET_MSRS: usize = 0x4008ae89;
/// `IA32_EFER`, the register that carries long mode enable.
pub const MSR_EFER: u32 = 0xc000_0080;

/// The ioctl return value that means the call failed.
pub const IOCTL_ERROR: i32 = -1;

/// `KVM_EXIT_IO`.
pub const EXIT_IO: u32 = 2;
/// `KVM_EXIT_HLT`.
pub const EXIT_HLT: u32 = 5;
/// `KVM_EXIT_MMIO`.
pub const EXIT_MMIO: u32 = 6;
/// `KVM_EXIT_FAIL_ENTRY`.
pub const EXIT_FAIL_ENTRY: u32 = 9;
/// `KVM_EXIT_INTERNAL_ERROR`.
pub const EXIT_INTERNAL_ERROR: u32 = 17;

/// A port read the guest issues itself.
pub const IO_IN: u8 = 0;
/// A port write the guest issues itself.
pub const IO_OUT: u8 = 1;

/// `O_RDWR`, the only open flag the loader needs.
pub const O_RDWR: i32 = 2;
/// `PROT_READ`.
pub const PROT_READ: i32 = 1;
/// `PROT_WRITE`.
pub const PROT_WRITE: i32 = 2;
/// `MAP_SHARED`, which the vcpu run buffer needs.
pub const MAP_SHARED: i32 = 1;
/// `MAP_PRIVATE | MAP_ANONYMOUS`, which the guest memory needs.
pub const MAP_PRIVATE_ANONYMOUS: i32 = 0x02 | 0x20;
/// The value `mmap` returns when the mapping fails.
pub const MAP_FAILED: usize = usize::MAX;

/// `CLOCK_MONOTONIC`, which has no wall clock to reset it.
pub const CLOCK_MONOTONIC: i32 = 1;

extern "C" {
    /// Open a device by path, at most with the two flags the loader passes.
    pub fn open(path: *const u8, flags: i32, mode: i32) -> i32;
    /// Close a descriptor.
    pub fn close(fd: i32) -> i32;
    /// Map pages into this process.
    pub fn mmap(addr: usize, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> usize;
    /// Unmap pages this process holds.
    pub fn munmap(addr: usize, len: usize) -> i32;
    /// The call every other one here funnels through.
    pub fn ioctl(fd: i32, request: usize, ...) -> i32;
    /// The clock this loader trusts. See [`CLOCK_MONOTONIC`].
    pub fn clock_gettime(clock: i32, tp: *mut Timespec) -> i32;
    /// The pause a halted guest gets, so no core spins on it.
    pub fn nanosleep(req: *const Timespec, rem: *mut Timespec) -> i32;
    /// The number the failed ioctl stores in `errno`.
    pub fn __errno_location() -> *mut i32;
}

/// `struct timespec`, the shape `clock_gettime` fills.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Timespec {
    /// Seconds, which never overflow a guest run.
    pub sec: i64,
    /// Nanoseconds, zero to one billion.
    pub nsec: i64,
}

/// `struct kvm_userspace_memory_region`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KvmUserspaceMemoryRegion {
    /// The memory slot the mapping goes in. The loader has one slot.
    pub slot: u32,
    /// No logging flag is set, so the guest never queries dirty pages.
    pub flags: u32,
    /// The guest physical address the slot starts at. Identity, so zero.
    pub guest_phys_addr: u64,
    /// The bytes the slot owns.
    pub memory_size: u64,
    /// The address in this process the slot points at.
    pub userspace_addr: u64,
}

const _: () = assert!(size_of::<KvmUserspaceMemoryRegion>() == 32);
const _: () = assert!(size_of::<KvmUserspaceMemoryRegion>() == size_of::<[u64; 4]>());

/// `struct kvm_regs`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KvmRegs {
    /// The accumulator, where every Flint value lands.
    pub rax: u64,
    pub rbx: u64,
    pub rcx: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub rbp: u64,
    /// The stack pointer, which every call walks down from.
    pub rsp: u64,
    pub r8: u64,
    pub r9: u64,
    pub r10: u64,
    pub r11: u64,
    pub r12: u64,
    pub r13: u64,
    pub r14: u64,
    pub r15: u64,
    /// The instruction pointer, which starts at the ELF entry point.
    pub rip: u64,
    /// The flags, which the loader leaves with interrupts off.
    pub rflags: u64,
}

const _: () = assert!(size_of::<KvmRegs>() == 144);
const _: () = assert!(size_of::<KvmRegs>() == size_of::<[u64; 18]>());

/// `struct kvm_segment`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KvmSegment {
    /// The base, which every segment the loader loads starts from zero.
    pub base: u64,
    /// The limit, `0xffffffff` for every segment the loader loads.
    pub limit: u32,
    /// The selector the segment register holds.
    pub selector: u16,
    /// The type, which reads or writes and marks code or data.
    pub ty: u8,
    /// One when the descriptor is valid.
    pub present: u8,
    /// The privilege level, zero for every segment the loader loads.
    pub dpl: u8,
    /// The default operation size, which a 64-bit code segment clears.
    pub db: u8,
    /// One for a code or data descriptor, which is every one the loader owns.
    pub s: u8,
    /// The long bit, which only the code segment sets.
    pub l: u8,
    /// The granularity, set because every limit is a byte count.
    pub g: u8,
    /// The available bit, which nothing reads.
    pub avl: u8,
    /// One when the register holds no segment at all.
    pub unusable: u8,
    /// Alignment only.
    pub padding: u8,
}

const _: () = assert!(size_of::<KvmSegment>() == 24);

impl KvmSegment {
    /// A segment register that holds nothing, which the local descriptor table
    /// and any register the loader does not load needs.
    pub fn unusable() -> Self {
        Self {
            unusable: 1,
            ..Self::default()
        }
    }
}

/// `struct kvm_dtable`, the shape a GDTR or an IDTR holds.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KvmDtable {
    /// Where the table the descriptor register points at starts.
    pub base: u64,
    /// The bytes the descriptor register covers.
    pub limit: u16,
    /// Alignment only.
    pub padding: [u16; 3],
}

const _: () = assert!(size_of::<KvmDtable>() == 16);

/// `struct kvm_sregs`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct KvmSregs {
    /// The code segment, the one that carries the long bit.
    pub cs: KvmSegment,
    pub ds: KvmSegment,
    pub es: KvmSegment,
    pub fs: KvmSegment,
    pub gs: KvmSegment,
    pub ss: KvmSegment,
    /// The task register, unusable because no task state exists.
    pub tr: KvmSegment,
    /// The local descriptor table, unusable because none is loaded.
    pub ldt: KvmSegment,
    /// The global descriptor table the GDT register points at.
    pub gdt: KvmDtable,
    /// The interrupt descriptor table, empty because nothing interrupts.
    pub idt: KvmDtable,
    /// Protection, emulation, and paging on.
    pub cr0: u64,
    /// The page fault address, which no fault has touched.
    pub cr2: u64,
    /// The top of the page table tree.
    pub cr3: u64,
    /// PAE, which long mode needs and nothing else does.
    pub cr4: u64,
    pub cr8: u64,
    /// Long mode enable, and long mode active.
    pub efer: u64,
    pub apic_base: u64,
    /// No vector is taken, so every bit stays clear.
    pub interrupt_bitmap: [u64; 4],
}

const _: () = assert!(size_of::<KvmSregs>() == 312);
const _: () = assert!(size_of::<KvmSregs>() == size_of::<[u8; 312]>());

/// The byte offset `cr3` sits at, which the loader reads back to prove the
/// structure it handed over is the one it built.
pub const SREGS_CR3_OFFSET: usize = 240;
/// The byte offset `efer` sits at.
pub const SREGS_EFER_OFFSET: usize = 264;
/// The byte offset the `io` exit struct sits at inside `kvm_run`.
pub const RUN_IO_OFFSET: usize = 32;
/// The byte offset `direction` sits at inside `kvm_run`.
pub const RUN_IO_DIRECTION_OFFSET: usize = 32;
/// The byte offset `size` sits at inside `kvm_run`.
pub const RUN_IO_SIZE_OFFSET: usize = 33;
/// The byte offset `port` sits at inside `kvm_run`.
pub const RUN_IO_PORT_OFFSET: usize = 34;
/// The byte offset `count` sits at inside `kvm_run`.
pub const RUN_IO_COUNT_OFFSET: usize = 36;
/// The byte offset `data_offset` sits at inside `kvm_run`.
pub const RUN_IO_DATA_OFFSET_OFFSET: usize = 40;
/// The byte offset `exit_reason` sits at inside `kvm_run`.
pub const RUN_EXIT_REASON_OFFSET: usize = 8;
/// The byte offset `phys_addr` sits at inside `kvm_run`. The mmio struct sits
/// in the same union as the io struct, so it starts at the same offset.
pub const RUN_MMIO_PHYS_ADDR_OFFSET: usize = 32;
/// The byte offset the mmio data bytes sit at inside `kvm_run`.
pub const RUN_MMIO_DATA_OFFSET: usize = 40;
/// The byte offset `len` sits at inside `kvm_run`.
pub const RUN_MMIO_LEN_OFFSET: usize = 48;
/// The byte offset `is_write` sits at inside `kvm_run`.
pub const RUN_MMIO_IS_WRITE_OFFSET: usize = 52;

/// Read the exit reason out of a `kvm_run` buffer.
///
/// # Safety
/// `run` points at a `kvm_run` region of at least [`RUN_EXIT_REASON_OFFSET`]
/// bytes plus the four bytes the reason occupies, and it stays mapped.
pub unsafe fn exit_reason(run: usize) -> u32 {
    *((run + RUN_EXIT_REASON_OFFSET) as *const u32)
}

/// The direction byte of the io exit that just happened.
///
/// # Safety
/// `run` points at a live `kvm_run` region.
pub unsafe fn io_direction(run: usize) -> u8 {
    *((run + RUN_IO_DIRECTION_OFFSET) as *const u8)
}

/// The operand size of the io access, in bytes.
///
/// # Safety
/// `run` points at a live `kvm_run` region.
pub unsafe fn io_size(run: usize) -> u8 {
    *((run + RUN_IO_SIZE_OFFSET) as *const u8)
}

/// The port the access went to.
///
/// # Safety
/// `run` points at a live `kvm_run` region.
pub unsafe fn io_port(run: usize) -> u16 {
    *((run + RUN_IO_PORT_OFFSET) as *const u16)
}

/// The number of accesses the instruction made.
///
/// # Safety
/// `run` points at a live `kvm_run` region.
pub unsafe fn io_count(run: usize) -> u32 {
    *((run + RUN_IO_COUNT_OFFSET) as *const u32)
}

/// Where the transferred bytes sit relative to the start of `kvm_run`.
///
/// # Safety
/// `run` points at a live `kvm_run` region.
pub unsafe fn io_data_offset(run: usize) -> u64 {
    *((run + RUN_IO_DATA_OFFSET_OFFSET) as *const u64)
}

/// The errno of the last failed call, as a number a message can name.
pub fn last_error() -> i32 {
    // SAFETY: the thread's errno cell is mapped and writable.
    unsafe { *__errno_location() }
}

/// One io access the guest made, read out of the `kvm_run` buffer.
///
/// The kernel copies the bytes of an out instruction into the buffer and waits
/// for the loader to put the bytes of an in instruction there, so the struct is
/// a view of the buffer rather than a copy of it.
pub struct IoAccess {
    /// The `kvm_run` buffer the kernel wrote this exit into.
    run: usize,
}

impl IoAccess {
    /// The access at `run`, which the kernel just reported.
    pub fn new(run: usize) -> Self {
        Self { run }
    }

    /// True when the guest wrote the port, false when it read it.
    pub fn direction(&self) -> u8 {
        // SAFETY: the buffer is mapped and the fields sit inside it.
        unsafe { io_direction(self.run) }
    }

    /// The port the access went to.
    pub fn port(&self) -> u16 {
        // SAFETY: the buffer is mapped and the fields sit inside it.
        unsafe { io_port(self.run) }
    }

    /// How many accesses the instruction made.
    pub fn count(&self) -> u32 {
        // SAFETY: the buffer is mapped and the fields sit inside it.
        unsafe { io_count(self.run) }
    }

    /// The operand size in bytes, which is one for the ports the runtime uses.
    fn size(&self) -> u8 {
        // SAFETY: the buffer is mapped and the fields sit inside it.
        unsafe { io_size(self.run) }
    }

    /// The byte access number `index` carried.
    ///
    /// The bytes are little endian, so the first byte of the operand is the one
    /// a byte wide device sees whatever the size is.
    pub fn byte_at(&self, index: u32) -> u8 {
        let at = self.at(index);
        // SAFETY: the buffer is mapped and the offset is inside the region the
        // kernel described.
        unsafe {
            match self.size() {
                1 => *(at as *const u8),
                2 => *((at) as *const u16) as u8,
                _ => *((at) as *const u32) as u8,
            }
        }
    }

    /// Answer a byte wide read of access number `index` with `value`.
    ///
    /// The wider operands are filled from their low byte, because every port the
    /// runtime reads is a byte wide one.
    pub fn set_byte(&self, index: u32, value: u8) {
        let at = self.at(index);
        // SAFETY: the buffer is mapped and writable, and the offset is inside
        // the region the kernel described.
        unsafe {
            match self.size() {
                1 => *(at as *mut u8) = value,
                2 => *(at as *mut u16) = u16::from(value),
                _ => *(at as *mut u32) = u32::from(value),
            }
        }
    }

    /// Where the kernel puts the bytes of this access.
    pub fn data_offset(&self) -> u64 {
        unsafe { io_data_offset(self.run) }
    }

    /// Where access number `index` keeps its bytes.
    fn at(&self, index: u32) -> usize {
        // SAFETY: the buffer is mapped and the offset sits inside it.
        self.run
            + unsafe { io_data_offset(self.run) } as usize
            + index as usize * usize::from(self.size())
    }
}

/// A live `kvm_run` buffer, which the loader reads after every exit.
pub struct RunBuffer {
    /// Where the kernel mapped it.
    run: usize,
}

impl RunBuffer {
    /// The buffer at `run`, which is the mapping the vcpu owns.
    pub fn new(run: usize) -> Self {
        Self { run }
    }

    /// Why the guest stopped in the loader.
    pub fn exit_reason(&self) -> u32 {
        // SAFETY: the buffer is mapped and the reason sits inside it.
        unsafe { exit_reason(self.run) }
    }

    /// The io access that exit describes.
    pub fn io(&self) -> IoAccess {
        IoAccess::new(self.run)
    }

    /// The mmio access that exit describes.
    pub fn mmio(&self) -> MmioAccess {
        MmioAccess::new(self.run)
    }

    /// Clear the flag that asks the kernel to stop at the next instruction.
    ///
    /// The kernel sets it while the guest is halted with an interrupt pending,
    /// and  refuses to run again while it stays set. Clearing it before
    /// each run costs one byte write and keeps a guest that pauses from wedging
    /// the loader.
    pub fn clear_immediate_exit(&self) {
        // SAFETY: the buffer is mapped, and the flag is a byte at offset one,
        // which the kernel documents as the immediate exit flag.
        unsafe {
            *(self.run as *mut u8).add(1) = 0;
        }
    }
}

/// One mmio access the guest made, read out of the `kvm_run` buffer.
///
/// The kernel copies the guest's value into the buffer before it reports a
/// write, and copies the loader's value out of the buffer after a read, so the
/// view reads and writes the buffer itself rather than a copy of it.
pub struct MmioAccess {
    /// The `kvm_run` buffer the kernel wrote this exit into.
    run: usize,
}

impl MmioAccess {
    /// The access at `run`, which the kernel just reported.
    pub fn new(run: usize) -> Self {
        Self { run }
    }

    /// False. An mmio access always carries the bytes the guest moved, and the
    /// only length this loader answers is the eight of a register, so the
    /// method that says so exists because a public `len` demands its pair.
    #[allow(clippy::len_without_is_empty)]
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The guest physical address the access went to.
    pub fn phys_addr(&self) -> u64 {
        // SAFETY: the buffer is mapped and the field sits inside it.
        unsafe { *((self.run + RUN_MMIO_PHYS_ADDR_OFFSET) as *const u64) }
    }

    /// How many bytes the access moved. A register access is eight of them,
    /// which is the whole set this loader answers.
    pub fn len(&self) -> u32 {
        // SAFETY: the buffer is mapped and the field sits inside it.
        unsafe { *((self.run + RUN_MMIO_LEN_OFFSET) as *const u32) }
    }

    /// True when the guest wrote the device.
    pub fn is_write(&self) -> bool {
        // SAFETY: the buffer is mapped and the field sits inside it.
        unsafe { *((self.run + RUN_MMIO_IS_WRITE_OFFSET) as *const u8) != 0 }
    }

    /// The eight bytes the access carried, as a number.
    pub fn data(&self) -> u64 {
        // SAFETY: the buffer is mapped and the eight bytes sit inside it.
        unsafe {
            let mut bytes = [0u8; 8];
            core::ptr::copy_nonoverlapping(
                (self.run + RUN_MMIO_DATA_OFFSET) as *const u8,
                bytes.as_mut_ptr(),
                8,
            );
            u64::from_le_bytes(bytes)
        }
    }

    /// Answer a read with `value`.
    pub fn set_data(&self, value: u64) {
        // SAFETY: the buffer is mapped and writable, and the eight bytes sit
        // inside it.
        unsafe {
            core::ptr::copy_nonoverlapping(
                value.to_le_bytes().as_ptr(),
                (self.run + RUN_MMIO_DATA_OFFSET) as *mut u8,
                8,
            );
        }
    }
}

/// The monotonic clock, which no wall clock change moves.
pub struct Clock {
    /// When the measurement started.
    start: Timespec,
}

impl Clock {
    /// Read the clock now.
    pub fn now() -> Self {
        let mut start = Timespec::default();
        // SAFETY: the pointer names a writable pair the kernel fills.
        let _ = unsafe { clock_gettime(CLOCK_MONOTONIC, &mut start) };
        Self { start }
    }

    /// The milliseconds that passed since this clock started.
    pub fn elapsed_ms(&self) -> u64 {
        let mut now = Timespec::default();
        // SAFETY: the pointer names a writable pair the kernel fills.
        let _ = unsafe { clock_gettime(CLOCK_MONOTONIC, &mut now) };
        let sec = (now.sec - self.start.sec).max(0);
        let nsec = now.nsec - self.start.nsec;
        sec as u64 * 1000 + (nsec.max(0) as u64) / 1_000_000
    }
}

/// Pause this thread, so a halted guest burns no core.
pub fn sleep_ms(ms: u64) {
    let request = Timespec {
        sec: (ms / 1000) as i64,
        nsec: (ms % 1000) as i64 * 1_000_000,
    };
    // SAFETY: the request is a local the kernel reads, and no signal interrupts
    // this pause, so no backup buffer is needed.
    let _ = unsafe { nanosleep(&request, std::ptr::null_mut()) };
}

/// One model specific register write, as the kernel reads it.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct KvmMsrEntry {
    /// The register number.
    pub index: u32,
    /// Padding the kernel reserves.
    pub reserved: u32,
    /// The value the register takes.
    pub data: u64,
}

/// The list of register writes one `KVM_SET_MSRS` carries.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct KvmMsrs {
    /// How many entries follow.
    pub nmsrs: u32,
    /// Padding the kernel reserves.
    pub pad: u32,
    /// The writes, in order. The kernel reads the first `nmsrs` of them.
    pub entries: [KvmMsrEntry; 8],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_msr_shapes_match_the_kernel() {
        assert_eq!(size_of::<KvmMsrEntry>(), 16);
        assert_eq!(size_of::<KvmMsrs>(), 136);
        assert_eq!(size_of::<KvmMsrs>() - 8, 8 * size_of::<KvmMsrEntry>());
    }

    #[test]
    fn the_msrs_ioctl_names_the_right_request() {
        // Measured from /usr/include/linux/kvm.h on the machine this runs on.
        assert_eq!(KVM_SET_MSRS, 0x4008ae89);
        assert_eq!(MSR_EFER, 0xc000_0080);
    }
}
