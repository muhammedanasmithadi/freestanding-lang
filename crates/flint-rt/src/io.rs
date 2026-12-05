//! The two operations the runtime needs from the outside world, and the one
//! implementation per target that provides them.

#[cfg(target_os = "none")]
use core::sync::atomic::{AtomicBool, Ordering};

/// Reading a byte, writing a byte, and stopping the program.
///
/// The read answers `None` when no byte ever arrived, which is the only answer
/// a guest with nobody typing can give and the answer a host gives at the end
/// of its input. A program that waits for a byte it will never get answers an
/// empty line rather than hanging, because a guest has no clock to time out on.
pub trait Io {
    /// Read one byte, or `None` when no byte ever arrived.
    fn get_byte(&mut self) -> Option<u8>;
    /// Write one byte.
    fn put_byte(&mut self, byte: u8);
    /// Stop, with a status the caller can read.
    fn exit(&mut self, code: i32) -> !;
}

/// Write `value` in decimal, with no leading zeros.
pub fn write_u64(out: &mut dyn FnMut(u8), mut value: u64) {
    // One digit per byte, and a u64 has at most 20 digits.
    let mut digits = [0u8; 20];
    let mut len = digits.len();
    loop {
        len -= 1;
        digits[len] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    for byte in &digits[len..] {
        out(*byte);
    }
}

/// Write `value` in lower case hex, with no prefix.
pub fn write_hex_u64(out: &mut dyn FnMut(u8), mut value: u64) {
    let mut digits = [0u8; 16];
    let mut len = digits.len();
    loop {
        len -= 1;
        let nibble = (value & 0x0f) as u8;
        digits[len] = if nibble < 10 {
            b'0' + nibble
        } else {
            b'a' + nibble - 10
        };
        value >>= 4;
        if value == 0 {
            break;
        }
    }
    for byte in &digits[len..] {
        out(*byte);
    }
}

/// Write the bytes of `text`.
pub fn write_str(out: &mut dyn FnMut(u8), text: &str) {
    for byte in text.as_bytes() {
        out(*byte);
    }
}

/// The 8250 UART at COM1. The guest writes its console through these two ports.
#[cfg(target_os = "none")]
const UART_DATA: u16 = 0x3f8;

#[cfg(target_os = "none")]
const UART_LINE_STATUS: u16 = 0x3fd;

/// Bit 5 of the line status register. The transmit holding register is empty.
#[cfg(target_os = "none")]
const THRE: u8 = 0x20;

#[cfg(target_os = "none")]
static UART_READY: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "none")]
pub fn port_in(port: u16) -> u8 {
    let value: u8;
    // SAFETY: reading an I/O port has no memory side effect and cannot fault,
    // and the guest owns every port this runtime names.
    unsafe {
        core::arch::asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack));
    }
    value
}

#[cfg(target_os = "none")]
pub fn port_out(port: u16, value: u8) {
    // SAFETY: writing an I/O port has no memory side effect and cannot fault,
    // and the guest owns every port this runtime names.
    unsafe {
        core::arch::asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack));
    }
}

/// The serial console of a guest with no operating system.
#[cfg(target_os = "none")]
pub struct GuestIo;

#[cfg(target_os = "none")]
impl GuestIo {
    /// The console as a fresh value. The port itself is initialised once.
    pub const fn new() -> Self {
        Self
    }

    /// Put the 8250 into 115200 8N1 with a working FIFO.
    ///
    /// Swapping the flag makes the first caller do the work and every later
    /// caller skip it, so the port is programmed once per boot.
    fn initialise() {
        if UART_READY.swap(true, Ordering::Relaxed) {
            return;
        }
        // Each write goes to a register the 8250 maps at 0x3f8.
        // DLAB on, so the divisor is writable.
        port_out(UART_DATA + 3, 0x80);
        // Divisor 1, which is 115200 baud.
        port_out(UART_DATA, 0x01);
        port_out(UART_DATA + 1, 0x00);
        // DLAB off, 8 data bits, no parity, one stop bit.
        port_out(UART_DATA + 3, 0x03);
        // FIFO on, both halves cleared, 14 byte trigger.
        port_out(UART_DATA + 2, 0xc7);
    }
}

#[cfg(target_os = "none")]
impl Default for GuestIo {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "none")]
impl Io for GuestIo {
    fn get_byte(&mut self) -> Option<u8> {
        Self::initialise();
        // Bit 0 of the line status register. A byte waited for in the receive
        // holding register, which is the one bit that says a read is honest.
        const DATA_READY: u8 = 0x01;
        if port_in(UART_LINE_STATUS) & DATA_READY == 0 {
            return None;
        }
        Some(port_in(UART_DATA))
    }

    fn put_byte(&mut self, byte: u8) {
        Self::initialise();
        while port_in(UART_LINE_STATUS) & THRE == 0 {
            // SAFETY: the pause instruction cannot fault and touches no memory.
            unsafe {
                core::arch::asm!("pause", options(nomem, nostack));
            }
        }
        // The data register is mapped at 0x3f8, and the transmit holding
        // register is empty, so this byte is the next one on the wire.
        port_out(UART_DATA, byte);
    }

    fn exit(&mut self, code: i32) -> ! {
        // The exit port is reserved for the runtime's own handshake.
        port_out(crate::EXIT_PORT, crate::guest_exit_code(code));
        // SAFETY: halting cannot fault and touches no memory.
        loop {
            unsafe {
                core::arch::asm!("hlt", options(nomem, nostack));
            }
        }
    }
}

/// The console of the hosted test build. Raw syscalls, no libc.
#[cfg(not(target_os = "none"))]
pub struct HostIo;

#[cfg(not(target_os = "none"))]
impl HostIo {
    /// The hosted console as a fresh value.
    pub const fn new() -> Self {
        Self
    }

    /// Write one byte to file descriptor 1 with the `write` syscall.
    fn sys_write_fd1(&self, byte: u8) {
        let buffer: [u8; 1] = [byte];
        let _written: isize;
        // SAFETY: the syscall gets a valid one byte buffer and a length that
        // matches it, and the kernel never writes through the pointer.
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") 1isize => _written,
                in("rdi") 1isize,
                in("rsi") buffer.as_ptr(),
                in("rdx") 1isize,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, readonly),
            );
        }
    }

    /// Read one byte from file descriptor 0 with the `read` syscall.
    ///
    /// The kernel answers zero at the end of the input, which is the only way a
    /// hosted run says there is nothing more, so the caller reads that as `None`
    /// rather than as a byte. A read that blocks waits for a keystroke, which is
    /// what a console is for.
    fn sys_read_fd0(&self, byte: &mut u8) -> Option<u8> {
        let got: isize;
        // SAFETY: the syscall gets a valid one byte buffer it may write, a
        // length that matches it, and the kernel never reads past the length.
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") 0isize => got,
                in("rdi") 0isize,
                in("rsi") byte as *mut u8,
                in("rdx") 1isize,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack),
            );
        }
        if got == 1 {
            Some(*byte)
        } else {
            None
        }
    }

    /// Stop every thread of this process with the `exit_group` syscall.
    fn sys_exit_group(&self, code: i32) {
        let _never: isize;
        // SAFETY: the syscall takes only the status, and it never returns.
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") 231isize => _never,
                in("rdi") code as isize,
                lateout("rcx") _,
                lateout("r11") _,
                options(nostack, readonly),
            );
        }
    }
}

#[cfg(not(target_os = "none"))]
impl Default for HostIo {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "none"))]
impl Io for HostIo {
    fn get_byte(&mut self) -> Option<u8> {
        let mut byte: u8 = 0;
        self.sys_read_fd0(&mut byte)
    }

    fn put_byte(&mut self, byte: u8) {
        self.sys_write_fd1(byte);
    }

    fn exit(&mut self, code: i32) -> ! {
        self.sys_exit_group(code);
        // The kernel did not honour the syscall, so burn the thread instead of
        // returning out of a function that cannot return.
        loop {
            // SAFETY: the pause instruction cannot fault and touches no memory.
            unsafe {
                core::arch::asm!("pause", options(nomem, nostack));
            }
        }
    }
}

/// The io this build talks through, chosen by the target and never by a cargo
/// feature.
#[cfg(target_os = "none")]
pub type SelectedIo = GuestIo;

#[cfg(not(target_os = "none"))]
pub type SelectedIo = HostIo;
