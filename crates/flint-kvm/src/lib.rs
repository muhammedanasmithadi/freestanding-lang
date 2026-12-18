//! Boot a Flint image on the host CPU and read its serial port.
//!
//! The loader maps one region of guest RAM, builds the page tables and the
//! descriptor tables a long mode CPU needs inside that region, copies the image
//! into it, and runs one vcpu. Every port the guest touches stops in the loader,
//! which answers the line status register the runtime waits on and captures both
//! the bytes the guest prints and the status it exits with.
//!
//! No operating system sits in the picture. The guest has no file system, no
//! input, and no clock. The port is the interface.

pub mod elf;
pub mod machine;
pub mod sys;

use std::path::Path;

/// The bytes of guest RAM the loader maps. Identity mapped, so the address the
/// guest writes is the address it reads.
pub const GUEST_MEMORY_BYTES: u64 = 64 * 1024 * 1024;

/// Bytes the loader adds to the guest's tables for the device page, which holds
/// no RAM. The page tables already round up to two megabytes, so this is the
/// first whole step past the guest's own memory.
pub const DEVICE_PAGE: u64 = 2 * 1024 * 1024;

/// The one device register the loader emulates, and the only address a program
/// may name. It is the first byte past the guest's RAM, so a load or a store
/// there is a device access and not a memory access.
pub const DEVICE_ADDRESS: u64 = 0x4000000;

/// Bytes in the register the loader emulates.
const DEVICE_WORD_BYTES: u32 = 8;

/// The status a guest leaves with when the loader stops it for reaching a device
/// the loader does not model. The compiler refuses any address that is not on
/// the approved list, so this is the loader's answer to a compiler bug rather
/// than a program's, and it is Flint's own status rather than the loader's error.
pub const FLINT_TRAP_STATUS: u8 = 134;

/// How long a guest may run before the loader gives up on it.
pub const DEFAULT_DEADLINE_MS: u64 = 2000;

/// What one boot found.
#[derive(Debug, Clone)]
pub struct Run {
    /// The bytes the guest wrote to the serial port, in the order it wrote them.
    pub bytes: Vec<u8>,
    /// The status the guest wrote to the exit port, when it wrote one.
    pub status: Option<u8>,
    /// Why the boot ended without a status, when it did.
    pub note: Option<String>,
}

impl Run {
    /// The status the guest reported, or the reason there is none.
    pub fn status(&self) -> Option<u8> {
        self.status
    }

    /// True when the guest said what it was doing by exiting with a status.
    pub fn finished(&self) -> bool {
        self.status.is_some()
    }

    /// The exit code this loader itself should leave with.
    ///
    /// A guest status becomes the loader's status, so a shell reads the program's
    /// result from the command that booted it. A guest that never said exits
    /// 124, the conventional deadline status, and a caller that wants the number
    /// can read [`Run::note`] for the reason.
    pub fn exit_code(&self) -> u8 {
        self.status.unwrap_or(DEADLINE_EXIT_CODE)
    }
}

/// The status the loader leaves with when the guest never said.
pub const DEADLINE_EXIT_CODE: u8 = 124;

/// Boot the image at `path` and read what it printed.
///
/// A guest that writes the exit port stops, and the loader returns the bytes it
/// printed plus the status it left. A guest that never writes that port runs
/// until `deadline_ms` passes, and the run carries a note that says so.
///
/// An error means the guest never ran, which is a different thing from a guest
/// that ran and misbehaved.
pub fn run_image(path: &Path, deadline_ms: u64) -> Result<Run, String> {
    run_image_fed(path, deadline_ms, Vec::new())
}

/// Boot the image at `path` with `input` already waiting on its serial port.
pub fn run_image_fed(path: &Path, deadline_ms: u64, input: Vec<u8>) -> Result<Run, String> {
    let mut guest = GuestMemory::new()?;
    let (image, _segments) = elf::load(path, guest.bytes())?;
    // One page past the guest's RAM is mapped in the guest's own tables and
    // held outside the memory region the kernel gives the guest, so a load or a
    // store there is an MMIO exit the loader answers rather than a page fault
    // the guest cannot handle. The device register lives at the start of it.
    let pml4 = machine::write_page_tables(guest.bytes(), GUEST_MEMORY_BYTES + DEVICE_PAGE)?;
    let gdt_base = machine::write_gdt(guest.bytes())?;
    machine::write_trampoline(guest.bytes())?;

    let device = Device::open()?;
    device.check_api_version()?;
    let vm = device.create_vm()?;
    vm.attach(&guest.region())?;
    let mut vcpu = vm.create_vcpu()?;
    let run = vcpu.map_run()?;
    vcpu.set_regs(&machine::regs(image.entry));
    vcpu.set_sregs(&machine::sregs(pml4, gdt_base))?;
    // Long mode enable is written after the state, and only by the host. The
    // guest then finishes the transition itself.
    vcpu.set_efer_lme()?;

    let mut output = Output::with_input(input);
    let start = sys::Clock::now();
    let mut halted = false;
    // The status is written once, by the exit port, so the value the loop
    // starts with is never read.
    #[allow(unused_assignments)]
    let mut status: Option<u8> = None;
    // The one device register the loader emulates, which a program reads and
    // writes through the address the compiler approved.
    let mut device_register: u64 = 0;
    loop {
        if start.elapsed_ms() >= deadline_ms {
            return Ok(Run {
                bytes: output.bytes,
                status: None,
                note: Some(deadline_note(halted, deadline_ms)),
            });
        }
        run.clear_immediate_exit();
        vcpu.run()?;
        match run.exit_reason() {
            sys::EXIT_IO => {
                if let Some(code) = output.handle(run.io())? {
                    status = Some(code);
                    break;
                }
            }
            sys::EXIT_HLT => {
                // The runtime halts after it writes the exit port, so a halt
                // that arrives with no status means the guest stopped without
                // saying why. The loader gives it the deadline to say it, which
                // is the only channel the guest has.
                halted = true;
                sys::sleep_ms(1);
            }
            sys::EXIT_MMIO => {
                let access = run.mmio();
                if access.phys_addr() == DEVICE_ADDRESS
                    && access.len() == DEVICE_WORD_BYTES
                {
                    // The one register the loader emulates. A write leaves its
                    // value in the loader, and a read answers with what the
                    // loader holds, so a program sees a register that remembers
                    // what it was last written.
                    if access.is_write() {
                        device_register = access.data();
                    } else {
                        access.set_data(device_register);
                    }
                    continue;
                }
                // The checker refuses any address that is not the one it
                // approved, so a guest that reaches another device reached one
                // the compiler should have stopped. The loader reports it as
                // Flint's own status rather than as its own error, because the
                // program is what a caller runs and 134 is what Flint says a
                // trap is.
                //
                // Measured reachability, not assumed: an address inside the
                // device page but outside this one is a silent zero page on
                // this kernel, not an MMIO exit, so this branch is not reached
                // by any program a checked compiler could emit. It is kept as
                // the backstop rather than as a claim about what happens, and
                // the guarantee that matters is the one the checker carries:
                // an address outside the approved list is refused at compile
                // time and never reaches a guest.
                return Ok(Run {
                    bytes: output.bytes,
                    status: Some(FLINT_TRAP_STATUS),
                    note: Some(format!(
                        "the guest reached 0x{:x}, which is not a device this loader models",
                        access.phys_addr()
                    )),
                });
            }
            sys::EXIT_FAIL_ENTRY => {
                return Err("the kernel refused to enter the guest".to_string());
            }
            sys::EXIT_INTERNAL_ERROR => {
                return Err("the kernel hit an internal error running the guest".to_string());
            }
            other => {
                return Err(format!(
                    "the guest caused exit {other}, which the loader does not model"
                ));
            }
        }
    }

    Ok(Run {
        bytes: output.bytes,
        status,
        note: None,
    })
}

/// Why a guest that never exited did not finish.
fn deadline_note(halted: bool, deadline_ms: u64) -> String {
    if halted {
        format!(
            "the guest halted without writing 0x{:x}, so it never finished inside {deadline_ms} ms",
            machine::EXIT_PORT
        )
    } else {
        format!(
            "the guest did not write 0x{:x} inside {deadline_ms} ms",
            machine::EXIT_PORT
        )
    }
}

/// The guest memory: one anonymous mapping the loader fills and the kernel maps
/// into the guest.
struct GuestMemory {
    /// The mapping, which owns the bytes the guest sees.
    mapping: Mapping,
}

impl GuestMemory {
    /// Map the whole of guest RAM.
    fn new() -> Result<Self, String> {
        let mapping = Mapping::new(GUEST_MEMORY_BYTES as usize)?;
        Ok(Self { mapping })
    }

    /// The bytes the loader copies the image into.
    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the mapping is `len` writable bytes at `addr`, and this
        // borrow is the only one the loader takes.
        unsafe { std::slice::from_raw_parts_mut(self.mapping.addr as *mut u8, self.mapping.len) }
    }

    /// The memory region the kernel maps into the guest address space.
    fn region(&self) -> sys::KvmUserspaceMemoryRegion {
        sys::KvmUserspaceMemoryRegion {
            slot: 0,
            flags: 0,
            guest_phys_addr: 0,
            memory_size: GUEST_MEMORY_BYTES,
            userspace_addr: self.mapping.addr as u64,
        }
    }
}

/// The bytes a guest prints and the port events that carry meaning.
struct Output {
    /// Every byte the guest sent as data, in the order it sent them.
    bytes: Vec<u8>,
    /// True while the divisor latch is open, which turns a write to the data
    /// register into a baud divisor instead of a byte on the wire.
    divisor_latch: bool,
    /// The bytes waiting to be read, in the order the guest reads them. A guest
    /// with nothing here answers the line status with no data-ready bit, which
    /// is how a program that reads finishes instead of waiting for a keystroke
    /// no loader can deliver.
    input: Vec<u8>,
}

impl Output {
    /// The console with bytes already waiting for the guest to read.
    fn with_input(input: Vec<u8>) -> Self {
        Self {
            bytes: Vec::new(),
            divisor_latch: false,
            input,
        }
    }

    /// Handle one io exit. The answer is the status the guest left with.
    fn handle(&mut self, io: sys::IoAccess) -> Result<Option<u8>, String> {
        if io.direction() == sys::IO_OUT {
            for index in 0..io.count() {
                let byte = io.byte_at(index);
                match io.port() {
                    // The line control register opens and closes the latch. A
                    // byte written to the data register while the latch is open
                    // sets the baud divisor, so it is not a byte on the wire.
                    machine::SERIAL_LINE_CONTROL_PORT => {
                        self.divisor_latch = byte & 0x80 != 0;
                    }
                    machine::SERIAL_DATA_PORT if !self.divisor_latch => {
                        self.bytes.push(byte);
                    }
                    machine::SERIAL_DATA_PORT => {}
                    machine::EXIT_PORT => {
                        // The runtime writes the exit port once and then halts,
                        // so the first byte that arrives on it is the status.
                        return Ok(Some(byte));
                    }
                    _ => {}
                }
            }
            return Ok(None);
        }
        // A guest reads two registers. The line status register says whether a
        // byte is waiting, and the data register hands over the byte, which
        // leaves the queue.
        let answer = if io.port() == machine::SERIAL_STATUS_PORT {
            let ready = if self.input.is_empty() {
                0
            } else {
                machine::SERIAL_DATA_READY
            };
            machine::SERIAL_TRANSMIT_EMPTY | ready
        } else if io.port() == machine::SERIAL_DATA_PORT && !self.input.is_empty() {
            self.input.remove(0)
        } else {
            machine::UNMAPPED_PORT_READ
        };
        for index in 0..io.count() {
            io.set_byte(index, answer);
        }
        Ok(None)
    }
}

/// The `/dev/kvm` handle, and the calls that build a virtual machine on it.
struct Device {
    /// The descriptor `/dev/kvm` gave back.
    fd: i32,
}

impl Device {
    /// Open the KVM character device.
    fn open() -> Result<Self, String> {
        let path = b"/dev/kvm\0";
        // SAFETY: the path is a nul terminated array of bytes that lives as
        // long as the call.
        let fd = unsafe { sys::open(path.as_ptr() as *const i8, sys::O_RDWR, 0) };
        if fd < 0 {
            return Err(format!(
                "cannot open /dev/kvm (errno {}), so no guest can run",
                sys::last_error()
            ));
        }
        Ok(Self { fd })
    }

    /// Read the ABI version the kernel implements.
    ///
    /// The call takes no argument at all, and the kernel refuses the ioctl
    /// when one arrives, so nothing but the number travels.
    fn api_version(&self) -> Result<i32, String> {
        // SAFETY: the call names a descriptor this device owns, and passes the
        // null pointer the kernel insists on.
        let got = unsafe {
            sys::ioctl(
                self.fd,
                sys::KVM_GET_API_VERSION,
                std::ptr::null::<u8>(),
            )
        };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot read the KVM ABI version (errno {})",
                sys::last_error()
            ));
        }
        Ok(got)
    }

    /// The version the loader implements.
    const WANTED: i32 = 12;

    /// Check the kernel speaks the ABI the loader was written against.
    fn check_api_version(&self) -> Result<(), String> {
        let found = self.api_version()?;
        if found != Self::WANTED {
            return Err(format!(
                "the kernel speaks KVM ABI version {found}, and this loader speaks {}",
                Self::WANTED
            ));
        }
        Ok(())
    }

    /// Create the virtual machine the vcpu runs in.
    fn create_vm(&self) -> Result<Vm, String> {
        // SAFETY: the call names a descriptor this device owns, and takes the
        // machine type, which is zero for the one machine the kernel builds.
        let fd = unsafe { sys::ioctl(self.fd, sys::KVM_CREATE_VM, 0i64) };
        if fd == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot create a virtual machine (errno {})",
                sys::last_error()
            ));
        }
        Ok(Vm {
            fd,
            dev_fd: self.fd,
        })
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the descriptor is one this device owns and still open.
        unsafe { sys::close(self.fd) };
    }
}

/// The virtual machine, which owns one memory region and one vcpu.
struct Vm {
    /// The descriptor `KVM_CREATE_VM` gave back.
    fd: i32,
    /// The descriptor of the device this machine was created on. The shared run
    /// buffer is sized for the device rather than for the machine.
    dev_fd: i32,
}

impl Vm {
    /// Map guest RAM at guest physical address zero.
    fn attach(&self, region: &sys::KvmUserspaceMemoryRegion) -> Result<(), String> {
        // SAFETY: the pointer names a filled region struct that outlives the
        // call, and the kernel reads exactly its 32 bytes.
        let got = unsafe {
            sys::ioctl(
                self.fd,
                sys::KVM_SET_USER_MEMORY_REGION,
                region as *const sys::KvmUserspaceMemoryRegion,
            )
        };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot map {} bytes of guest memory (errno {})",
                region.memory_size,
                sys::last_error()
            ));
        }
        Ok(())
    }

    /// Create the vcpu the image runs on.
    fn create_vcpu(&self) -> Result<Vcpu, String> {
        // SAFETY: the call takes one argument, the vcpu number.
        let fd = unsafe { sys::ioctl(self.fd, sys::KVM_CREATE_VCPU, 0i64) };
        if fd == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot create a vcpu (errno {})",
                sys::last_error()
            ));
        }
        Ok(Vcpu {
            fd,
            dev_fd: self.dev_fd,
            run: Mapping { addr: 0, len: 0 },
        })
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        // SAFETY: the descriptor is one this machine owns and still open.
        unsafe { sys::close(self.fd) };
    }
}

/// The vcpu, its shared run buffer, and the calls that set it up.
struct Vcpu {
    /// The descriptor `KVM_CREATE_VCPU` gave back.
    fd: i32,
    /// The descriptor of the device that sizes the shared run buffer.
    dev_fd: i32,
    /// The `kvm_run` buffer the kernel writes its exits into.
    run: Mapping,
}

impl Vcpu {
    /// Map the `kvm_run` buffer the kernel hands its exits through.
    ///
    /// The size is a property of the device rather than of the vcpu, so the
    /// call that reads it goes to the device descriptor and takes no
    /// argument.
    fn map_run(&mut self) -> Result<sys::RunBuffer, String> {
        // SAFETY: the call names a descriptor this device owns, and passes the
        // null pointer the kernel insists on.
        let got = unsafe {
            sys::ioctl(
                self.dev_fd,
                sys::KVM_GET_VCPU_MMAP_SIZE,
                std::ptr::null::<u8>(),
            )
        };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot read the vcpu run buffer size (errno {})",
                sys::last_error()
            ));
        }
        if got <= 0 {
            return Err(format!(
                "the vcpu run buffer is {got} bytes, which cannot hold an exit"
            ));
        }
        let mapping = Mapping::shared(got as usize, self.fd)?;
        self.run = mapping;
        Ok(sys::RunBuffer::new(self.run.addr))
    }

    /// Load the general register state, including the entry point.
    fn set_regs(&self, regs: &sys::KvmRegs) {
        // SAFETY: the pointer names a filled struct the kernel reads entirely.
        let _ = unsafe { sys::ioctl(self.fd, sys::KVM_SET_REGS, regs as *const sys::KvmRegs) };
    }

    /// Load the segment and control register state that turns paging on.
    fn set_sregs(&self, sregs: &sys::KvmSregs) -> Result<(), String> {
        // SAFETY: the pointer names a filled struct the kernel reads entirely.
        let got = unsafe { sys::ioctl(self.fd, sys::KVM_SET_SREGS, sregs as *const sys::KvmSregs) };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot put the vcpu into long mode (errno {})",
                sys::last_error()
            ));
        }
        Ok(())
    }

    /// Enable long mode in the guest, by writing `IA32_EFER` from the host.
    ///
    /// The register cannot travel in `KVM_SET_SREGS` and the guest cannot write
    /// it either, so the host writes it after the state is set. The guest then
    /// enables paging, and the processor finishes the transition on its own.
    fn set_efer_lme(&self) -> Result<(), String> {
        let mut request = sys::KvmMsrs {
            nmsrs: 1,
            pad: 0,
            entries: [sys::KvmMsrEntry {
                index: sys::MSR_EFER,
                reserved: 0,
                data: machine::EFER_LME,
            }; 8],
        };
        request.entries[1] = sys::KvmMsrEntry::default();
        let got = unsafe { sys::ioctl(self.fd, sys::KVM_SET_MSRS, &request) };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot enable long mode in the guest (errno {})",
                sys::last_error()
            ));
        }
        Ok(())
    }

    /// Run the guest until something stops in the loader.
    ///
    /// The call passes an explicit zero as its third argument, which the kernel
    /// ignores because `KVM_RUN` is an `_IO` ioctl. Measured on this machine: a
    /// variadic call that leaves the third register undefined makes the kernel
    /// refuse the run with `EINVAL` after several exits, and the failure looks
    /// like a guest crash from the outside.
    fn run(&self) -> Result<(), String> {
        // SAFETY: the call names a vcpu this machine owns, and the zero is a
        // value the request ignores.
        let got = unsafe { sys::ioctl(self.fd, sys::KVM_RUN, 0u64) };
        if got == sys::IOCTL_ERROR {
            return Err(format!(
                "cannot run the guest (errno {})",
                sys::last_error()
            ));
        }
        Ok(())
    }
}

/// A region of memory the loader owns.
struct Mapping {
    /// Where the region starts, as an integer so the raw code can share it.
    addr: usize,
    /// How many bytes the region holds.
    len: usize,
}

impl Mapping {
    /// Map `len` bytes of private anonymous memory.
    fn new(len: usize) -> Result<Self, String> {
        // SAFETY: no address is requested, the length is a whole number of
        // bytes, and the flags ask for a fresh private zeroed region.
        let addr = unsafe {
            sys::mmap(
                0,
                len,
                sys::PROT_READ | sys::PROT_WRITE,
                sys::MAP_PRIVATE_ANONYMOUS,
                -1,
                0,
            )
        };
        if addr == sys::MAP_FAILED {
            return Err(format!(
                "cannot map {len} bytes of guest memory (errno {})",
                sys::last_error()
            ));
        }
        Ok(Self { addr, len })
    }

    /// Map `len` bytes of a descriptor's memory into this process.
    fn shared(len: usize, fd: i32) -> Result<Self, String> {
        // SAFETY: no address is requested, the length matches what the kernel
        // reported, and the flags ask for the shared region of that descriptor.
        let addr = unsafe {
            sys::mmap(
                0,
                len,
                sys::PROT_READ | sys::PROT_WRITE,
                sys::MAP_SHARED,
                fd,
                0,
            )
        };
        if addr == sys::MAP_FAILED {
            return Err(format!(
                "cannot map the {len} byte vcpu run buffer (errno {})",
                sys::last_error()
            ));
        }
        Ok(Self { addr, len })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if self.len == 0 {
            return;
        }
        // SAFETY: the address and length are the ones `mmap` returned.
        unsafe { sys::munmap(self.addr, self.len) };
    }
}
