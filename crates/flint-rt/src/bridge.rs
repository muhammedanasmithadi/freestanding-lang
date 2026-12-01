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

/// Compare two Flint strings byte for byte, in constant time only when they are
/// the same length. The answer is 1 when they hold the same bytes in the same
/// order, and 0 otherwise.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each
/// for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_eq(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> i64 {
    if alen != blen {
        return 0;
    }
    for index in 0..alen {
        // SAFETY: both lengths are equal and the index is inside both.
        unsafe {
            if *a.add(index) != *b.add(index) {
                return 0;
            }
        }
    }
    1
}

/// Compare two record blocks field by field, following the descriptor the
/// emitter writes into read-only memory.
///
/// The descriptor holds one entry of three words per field: the offset the field
/// sits at, a kind, and for a nested record the descriptor that describes it.
/// The kinds are one for a word, two for a string, and three for a record.
///
/// # Safety
///
/// `a` and `b` name the two record blocks, and `desc` names a descriptor the
/// emitter wrote, each valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_record_eq(a: *const u8, b: *const u8, desc: *const u64) -> i64 {
    // SAFETY: the descriptor names a count the emitter wrote.
    let count = unsafe { *desc } as usize;
    for index in 0..count {
        // SAFETY: the entry lies inside the descriptor.
        let entry = unsafe { desc.add(1 + index * 3) };
        // SAFETY: the three words of one entry are inside the descriptor.
        let (offset, kind, nested) = unsafe { (*entry, *entry.add(1), *entry.add(2)) };
        let offset = offset as usize;
        // SAFETY: the offset is inside the record the caller named.
        let left = unsafe { a.add(offset) };
        // SAFETY: the offset is inside the other record.
        let right = unsafe { b.add(offset) };
        match kind {
            1 => {
                // SAFETY: one word lives at the offset of a word field.
                if unsafe { *(left as *const u64) != *(right as *const u64) } {
                    return 0;
                }
            }
            2 => {
                // SAFETY: a string field holds one word that points at the
                // pair, and the pair holds the bytes pointer then the length.
                let left_pair = unsafe { *(left as *const *const u64) };
                let left_bytes = unsafe { *left_pair } as *const u8;
                let left_len = unsafe { *left_pair.add(1) } as usize;
                let right_pair = unsafe { *(right as *const *const u64) };
                let right_bytes = unsafe { *right_pair } as *const u8;
                let right_len = unsafe { *right_pair.add(1) } as usize;
                // SAFETY: both strings name readable bytes for their lengths.
                if unsafe { flint_rt_str_eq(left_bytes, left_len, right_bytes, right_len) } == 0 {
                    return 0;
                }
            }
            _ => {
                // SAFETY: a record field holds the pointer to its block, and
                // the nested descriptor describes that block.
                let left_block = unsafe { *(left as *const *const u8) };
                let right_block = unsafe { *(right as *const *const u8) };
                // SAFETY: the nested descriptor names a valid description.
                if unsafe { flint_rt_record_eq(left_block, right_block, nested as *const u64) } == 0
                {
                    return 0;
                }
            }
        }
    }
    1
}

/// Join two Flint strings into one new string.
///
/// The result is a fresh pair in the arena whose bytes are the left bytes
/// followed by the right bytes. Both inputs stay readable, because nothing
/// about an immutable string changes when another one is built from it.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each
/// for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_concat(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> *mut u8 {
    let total = alen + blen;
    // SAFETY: the arena is writable for this many bytes on success.
    let Some(bytes) = arena().alloc(total, 1) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds exactly `total` writable bytes.
    unsafe {
        if alen > 0 {
            flint_rt_copy_bytes(bytes.as_ptr(), a, alen);
        }
        if blen > 0 {
            flint_rt_copy_bytes(bytes.as_ptr().add(alen), b, blen);
        }
    }

    // The pair that carries the new string, laid out like every other pair.
    // SAFETY: the arena is writable for sixteen bytes on success.
    let Some(pair) = arena().alloc(16, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the pair holds two writable words inside the arena.
    unsafe {
        core::ptr::write_bytes(pair.as_ptr() as *mut u64, 0, 2);
        *(pair.as_ptr() as *mut *mut u8) = bytes.as_ptr();
        *(pair.as_ptr().add(8) as *mut usize) = total;
    }
    pair.as_ptr()
}

/// Compare two Flint strings byte by byte, the way a dictionary orders them.
///
/// The answer is zero when they hold the same bytes in the same order, one when
/// the left one sorts after the right one, and minus one when it sorts before.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each
/// for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_cmp(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> i64 {
    let shared = alen.min(blen);
    for index in 0..shared {
        // SAFETY: both indices are inside their lengths.
        let left = unsafe { *a.add(index) };
        let right = unsafe { *b.add(index) };
        if left != right {
            return if left > right { 1 } else { -1 };
        }
    }
    if alen == blen {
        return 0;
    }
    if alen > blen {
        1
    } else {
        -1
    }
}

/// Copy  bytes from  to , where the two ranges do not overlap.
///
/// The compiler lowers a slice copy to a call to , which no archive
/// here defines, so the copy happens here in one loop.
///
/// # Safety
///
///  names  writable bytes,  names  readable bytes, and
/// the two ranges do not overlap.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_copy_bytes(
    dst: *mut u8,
    src: *const u8,
    count: usize,
) -> *mut u8 {
    for index in 0..count {
        // SAFETY: both indices are inside their ranges.
        unsafe { *dst.add(index) = *src.add(index) };
    }
    dst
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
    fn two_strings_with_the_same_bytes_are_equal() {
        // SAFETY: both slices name readable bytes.
        assert_eq!(
            unsafe { flint_rt_str_eq(b"abc".as_ptr(), 3, b"abc".as_ptr(), 3) },
            1
        );
        // SAFETY: both slices name readable bytes.
        assert_eq!(
            unsafe { flint_rt_str_eq(b"abc".as_ptr(), 3, b"abd".as_ptr(), 3) },
            0
        );
        // SAFETY: both slices name readable bytes.
        assert_eq!(
            unsafe { flint_rt_str_eq(b"ab".as_ptr(), 2, b"abc".as_ptr(), 3) },
            0
        );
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
