//! The C ABI surface the code generator calls into.
//!
//! The generator emits calls to these symbols, so every signature here is
//! `extern "C"` and every name is stable assembly, not Rust mangling. A
//! signature change here breaks every emitted program, so it changes only when
//! the emitter changes with it.

use core::ptr;

use crate::arena::arena;
use crate::io::{write_str, write_u64, Io, SelectedIo};

/// The status a runtime trap exits with, picked as the conventional shell code
/// for an abort so a message and a status agree.
pub const TRAP_STATUS: i32 = 134;

/// Take `size` bytes aligned to `align` from the guest arena.
///
/// A null return means the arena is exhausted. The generator must handle that,
/// because a null value is not a name for anything.
#[no_mangle]
pub extern "C" fn flint_rt_alloc(size: usize, align: usize) -> *mut u8 {
    match arena().alloc(size, align) {
        Some(block) => block.as_ptr(),
        None => ptr::null_mut(),
    }
}

/// Take `size` zeroed bytes aligned to `align` from the guest arena.
#[no_mangle]
pub extern "C" fn flint_rt_alloc_zeroed(size: usize, align: usize) -> *mut u8 {
    match arena().alloc_zeroed(size, align) {
        Some(block) => block.as_ptr(),
        None => ptr::null_mut(),
    }
}

/// Drop every allocation at once. Nothing in the arena is readable after this,
/// and the caller knows that.
#[no_mangle]
pub extern "C" fn flint_rt_reset() {
    arena().reset()
}

/// Write one byte to the selected console.
#[no_mangle]
pub extern "C" fn flint_rt_put_byte(byte: u8) {
    SelectedIo::new().put_byte(byte)
}

/// Write `value` in decimal, with no newline.
#[no_mangle]
pub extern "C" fn flint_rt_put_i64(value: i64) {
    write_u64(&mut |byte| SelectedIo::new().put_byte(byte), value as u64)
}

/// Write `1` for a true value and `0` for a false one, with no newline.
#[no_mangle]
pub extern "C" fn flint_rt_put_bool(value: i64) {
    let byte = if value != 0 { b'1' } else { b'0' };
    SelectedIo::new().put_byte(byte)
}

/// Write `len` bytes from `ptr`, with no newline.
///
/// # Safety
///
/// `ptr` names `len` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_put_str(ptr: *const u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let text = unsafe { core::slice::from_raw_parts(ptr, len) };
    for byte in text {
        SelectedIo::new().put_byte(*byte);
    }
}

/// Stop with `code` as the guest status.
#[no_mangle]
pub extern "C" fn flint_rt_exit_with(code: i32) -> ! {
    SelectedIo::new().exit(code)
}

/// A trap reports the reason and stops. A guest with no operating system has no
/// signal to deliver, so the message is the whole report a person gets.
fn trap(reason: &str, code: i32) -> ! {
    {
        let mut io = SelectedIo::new();
        write_str(&mut |byte| io.put_byte(byte), reason);
    }
    flint_rt_exit_with(code)
}

/// Integer division by zero.
#[no_mangle]
pub extern "C" fn flint_rt_div_zero() -> ! {
    trap("flint: division by zero\n", TRAP_STATUS)
}

/// Signed integer overflow in `+`, `-`, or `*`.
#[no_mangle]
pub extern "C" fn flint_rt_overflow() -> ! {
    trap("flint: integer overflow\n", TRAP_STATUS)
}

/// The arena ran out before a program finished.
#[no_mangle]
pub extern "C" fn flint_rt_out_of_memory() -> ! {
    trap("flint: the arena is exhausted\n", TRAP_STATUS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bridge_allocates_from_the_one_arena() {
        flint_rt_reset();
        let first = flint_rt_alloc(32, 16);
        let second = flint_rt_alloc(32, 16);
        assert!(!first.is_null());
        assert!(!second.is_null());
        assert_eq!((first as usize) % 16, 0);
        // 32 bytes apart means no padding and no overlap.
        assert_eq!(second as usize - first as usize, 32);
    }

    #[test]
    fn a_failed_allocation_returns_null_and_leaves_the_arena_usable() {
        flint_rt_reset();
        let first = flint_rt_alloc(64, 16);
        assert_eq!(flint_rt_alloc(usize::MAX, 16), ptr::null_mut());
        let second = flint_rt_alloc(64, 16);
        assert!(!second.is_null());
        assert_eq!(second as usize - first as usize, 64);
    }

    #[test]
    fn a_reset_hands_back_the_first_address() {
        flint_rt_reset();
        let first = flint_rt_alloc(16, 16);
        flint_rt_reset();
        let second = flint_rt_alloc(16, 16);
        assert_eq!(first, second);
    }

    #[test]
    fn zeroed_memory_reads_as_zero() {
        flint_rt_reset();
        let block = flint_rt_alloc_zeroed(48, 16);
        assert!(!block.is_null());
        // SAFETY: the block holds 48 writable bytes and this is the only thread.
        let bytes = unsafe { core::slice::from_raw_parts(block, 48) };
        assert!(bytes.iter().all(|byte| *byte == 0));
    }
}
