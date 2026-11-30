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

/// Write `value` in signed decimal, with no newline.
#[no_mangle]
pub extern "C" fn flint_rt_put_i64(value: i64) {
    if value < 0 {
        SelectedIo::new().put_byte(b'-');
        write_u64(
            &mut |byte| SelectedIo::new().put_byte(byte),
            (value as i128).unsigned_abs() as u64,
        );
        return;
    }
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

/// The bytes a string literal holds, which is the first word of the pair the
/// emitter passes.
type StrPair = (*const u8, usize);

fn str_parts(ptr: *const u8, len: usize) -> StrPair {
    (ptr, len)
}

/// The number of bytes a Flint string holds.
///
/// # Safety
///
/// `ptr` names `len` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_len(ptr: *const u8, len: usize) -> i64 {
    str_parts(ptr, len).1 as i64
}

/// The byte at `index`, as the value a character code names.
///
/// # Safety
///
/// `ptr` names `len` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_at(ptr: *const u8, len: usize, index: i64) -> i64 {
    if index < 0 || index as usize >= len {
        flint_rt_index_out_of_range();
    }
    unsafe { *ptr.add(index as usize) as i64 }
}

/// A trap for an index that names no byte in the string.
fn flint_rt_index_out_of_range() -> ! {
    {
        let mut io = SelectedIo::new();
        write_str(&mut |byte| io.put_byte(byte), "flint: index out of range\n");
    }
    flint_rt_exit_with(TRAP_STATUS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_length_of_a_string_is_its_byte_count() {
        let text = b"hello";
        // SAFETY: the slice names five readable bytes.
        let len = unsafe { flint_rt_str_len(text.as_ptr(), text.len()) };
        assert_eq!(len, 5);
    }

    #[test]
    fn the_byte_at_an_index_is_that_byte() {
        let text = b"abc";
        // SAFETY: the slice names three readable bytes and the index is inside.
        let first = unsafe { flint_rt_str_at(text.as_ptr(), text.len(), 0) };
        let last = unsafe { flint_rt_str_at(text.as_ptr(), text.len(), 2) };
        assert_eq!(first, b'a' as i64);
        assert_eq!(last, b'c' as i64);
    }
}
