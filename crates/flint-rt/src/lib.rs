//! The runtime a Flint function body runs inside.
//!
//! No libc, no operating system, no heap allocator. The code generator calls
//! `flint_main`, and the guest entry `_start` sets up a stack and calls it.

#![cfg_attr(all(not(test), target_os = "none"), no_main)]
#![cfg_attr(all(not(test), target_os = "none"), no_std)]

pub mod arena;
pub mod bridge;
pub mod io;
pub mod stack;

/// The port a write to which stops the guest.
pub const EXIT_PORT: u16 = 0x501;

/// The byte a return code writes to `EXIT_PORT`. Only eight bits travel, so the
/// value is the code truncated to those bits.
pub const fn guest_exit_code(code: i32) -> u8 {
    code as u8
}

// The default program and the guest panic handler are the only two places here
// that touch a console, so the import is as narrow as they are.
#[cfg(any(feature = "default-main", all(target_os = "none", not(test))))]
use io::{Io, SelectedIo};

#[cfg(target_os = "none")]
use stack::flint_rt_init_stack;

/// The status a panic stops with. A panic cannot unwind and cannot print here.
#[cfg(all(target_os = "none", not(test)))]
const PANIC_EXIT_CODE: i32 = 134;

#[cfg(all(target_os = "none", not(test)))]
#[panic_handler]
fn on_panic(_: &core::panic::PanicInfo) -> ! {
    let mut io = SelectedIo::new();
    io.exit(PANIC_EXIT_CODE)
}

/// Bytes in the stack `_start` sets up. The stack is separate static memory, so
/// the arena can hand out every byte it owns.
#[cfg(target_os = "none")]
const GUEST_STACK_BYTES: usize = 256 * 1024;

#[cfg(target_os = "none")]
static GUEST_STACK: [u8; GUEST_STACK_BYTES] = [0; GUEST_STACK_BYTES];

// Without the default program, the code generator supplies `flint_main`. The
// entry only references the symbol, so an unresolved name is correct here.
#[cfg(all(target_os = "none", not(feature = "default-main")))]
unsafe extern "C" {
    fn flint_main() -> i32;
}

#[cfg(target_os = "none")]
core::arch::global_asm!(
    ".globl _start",
    "_start:",
    "lea rsp, [rip + {stack}]",
    "add rsp, {bytes}",
    "xor ebp, ebp",
    "and rsp, -16",
    "call {init}",
    "call {main}",
    "mov edi, eax",
    "call {exit}",
    "ud2",
    stack = sym GUEST_STACK,
    bytes = const GUEST_STACK_BYTES,
    init = sym flint_rt_init_stack,
    main = sym flint_main,
    exit = sym flint_exit,
);

#[cfg(target_os = "none")]
#[no_mangle]
extern "C" fn flint_exit(code: i32) -> ! {
    let mut io = SelectedIo::new();
    io.exit(code)
}

/// The default guest program, used when no generated code links here.
///
/// The code generator emits its own `flint_main`, so a build that includes the
/// generator sets `default-features = false` and the two never collide.
#[cfg(feature = "default-main")]
#[no_mangle]
pub extern "C" fn flint_main() -> i32 {
    let mut io = SelectedIo::new();
    let mut put = |byte: u8| io.put_byte(byte);

    let region = arena::arena();
    region.reset();
    // One 64 byte line always fits in the 1 MiB arena, so the None arm is dead
    // here. It reports rather than panics because a panic would drag the panic
    // machinery into the guest image.
    let Some(line) = region.alloc_zeroed(64, 16) else {
        return 70;
    };
    // SAFETY: the block is 64 writable bytes inside the arena, and this is the
    // only thread that can reach it. The byte writes keep the block live, so the
    // compiler cannot fold the allocation away.
    unsafe {
        let mut at = line.as_ptr();
        for _ in 0..64 {
            at.write(b'.');
            at = at.add(1);
        }
    }

    io::write_str(&mut put, SMOKE_LINE);
    io::write_str(&mut put, "used ");
    io::write_u64(&mut put, region.bytes_used() as u64);
    io::write_str(&mut put, " free ");
    io::write_u64(&mut put, region.bytes_free() as u64);
    io::write_str(&mut put, " bytes\n");

    0
}

/// The one line the smoke path writes. Stage 4 replaces this too.
#[cfg(feature = "default-main")]
const SMOKE_LINE: &str = "flint runtime ready\n";
