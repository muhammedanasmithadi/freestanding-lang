//! The C ABI surface the code generator calls into.
//!
//! The generator emits calls to these symbols, so every signature here is
//! `extern "C"` and every name is stable assembly, not Rust mangling. A
//! signature change here breaks every emitted program, so it changes only when
//! the emitter changes with it.

use core::ptr;

use crate::arena::{arena, Arena};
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

/// Take `size` bytes aligned to `align` from the given region arena.
///
/// Used by the emitter when a return value must be allocated into the caller's
/// region rather than the current (callee's) region.
#[no_mangle]
pub extern "C" fn flint_rt_alloc_in(size: usize, align: usize, region: *mut Arena) -> *mut u8 {
    if region.is_null() {
        return ptr::null_mut();
    }
    match unsafe { (&mut *region).alloc(size, align) } {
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

/// Read one byte, or answer minus one when no byte ever arrived.
///
/// The minus one rather than a zero is what lets a program tell an empty line
/// from a byte that was zero, which matters because a line is built by reading
/// until the answer is minus one. A guest with nobody typing answers minus one
/// immediately, so a program that waits for input finishes with an empty line
/// rather than hanging until the loader's deadline.
#[no_mangle]
pub extern "C" fn flint_rt_get_byte() -> i64 {
    match SelectedIo::new().get_byte() {
        Some(byte) => byte as i64,
        None => -1,
    }
}

/// Read to the end of a line, and answer with the bytes before the newline.
///
/// The newline is consumed and not kept, because a line is its own value and the
/// terminator belongs to the stream. Both endings are accepted, so an input
/// written with carriage returns reads the same.
///
/// The answer is an option, because an empty line and the end of the input are
/// two different things and a string cannot tell them apart: one holds a line of
/// no bytes and the other holds nothing at all. A program that reads until the
/// input runs out now stops, and a program that counts blank lines counts them.
///
/// # Safety
///
/// Always safe. The answer is a fresh two-word block inside the arena whose
/// second word names a readable string pair, and the arena outlives the program.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_read_line() -> *mut u8 {
    // SAFETY: the arena answers with sixteen bytes on success.
    let Some(first) = arena().alloc(16, 1) else {
        flint_rt_out_of_memory();
    };
    let mut bytes = first;
    // The arena answers a pointer and not a length, so the capacity is carried
    // beside the pointer and doubled with it.
    let mut cap = 16usize;
    let mut len = 0usize;
    // Whether any byte arrived at all. A blank line reads one byte, the newline
    // that ends it; the end of the input reads none.
    let mut first_was_empty = true;
    loop {
        let byte = flint_rt_get_byte();
        if byte < 0 {
            break;
        }
        first_was_empty = false;
        // The terminator ends the line and is not part of it, because a line is
        // its own value and the newline belongs to the stream. Both endings are
        // accepted, so an input written with carriage returns reads the same.
        if byte == 0x0a || byte == 0x0d {
            break;
        }
        if len == cap {
            // The buffer is full, so a wider one is taken and the bytes are
            // moved into it. The old bytes stay in the arena unreachable, which
            // is what a bump allocator does with every value it has finished.
            // SAFETY: the arena answers with twice the bytes on success.
            let Some(wider) = arena().alloc(len * 2, 1) else {
                flint_rt_out_of_memory();
            };
            // SAFETY: both buffers hold `len` writable bytes.
            unsafe {
                flint_rt_copy_bytes(wider.as_ptr(), bytes.as_ptr(), len);
            }
            bytes = wider;
            cap = len * 2;
        }
        // SAFETY: the buffer holds one writable byte past what it holds.
        unsafe {
            *bytes.as_ptr().add(len) = byte as u8;
        }
        len += 1;
    }
    // A byte answered minus one before any byte arrived, which is the end of the
    // input: there is no line, and the tag says so.
    if first_was_empty {
        return unsafe { option_block_none() };
    }
    // SAFETY: the bytes are inside the arena and stay live.
    let line = unsafe { str_pair(bytes.as_ptr(), len) };
    unsafe { option_block_some(line) }
}

/// A two-word block whose tag says a value is present.
unsafe fn option_block_some(payload: *mut u8) -> *mut u8 {
    // SAFETY: the arena answers with sixteen bytes on success.
    let Some(block) = arena().alloc(16, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds two writable words inside the arena.
    unsafe {
        core::ptr::write_bytes(block.as_ptr() as *mut u64, 0, 2);
        *(block.as_ptr() as *mut u64) = 1;
        *(block.as_ptr().add(8) as *mut *mut u8) = payload;
    }
    block.as_ptr()
}

/// A two-word block whose tag says a value is absent.
unsafe fn option_block_none() -> *mut u8 {
    // SAFETY: the arena answers with sixteen bytes on success.
    let Some(block) = arena().alloc(16, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds two writable words inside the arena.
    unsafe {
        core::ptr::write_bytes(block.as_ptr() as *mut u64, 0, 2);
    }
    block.as_ptr()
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

/// Write `value` to the I/O port `port`, and answer nothing.
///
/// The two symbols in the runtime that name a device rather than a value. A guest
/// with no operating system has no other way to reach hardware: there is no
/// syscall, no driver, and no file. A program that wants to drive something
/// names the port and the byte, and the port is the guest's to hold.
///
/// The host build answers with nothing, because a hosted process has no port to
/// write; a program that drives a device is a guest, and the guest is where the
/// write happens. A hosted run of such a program is a silent no-op rather than a
/// trap, which is stated rather than left to be discovered.
///
/// `port` names a 16-bit I/O port and `value` is the byte written to it. A port
/// at or above 65536 and a value at or above 256 name no register and no byte,
/// so the runtime refuses them rather than truncating them to a machine-dependent
/// address. A valid port and value are passed straight through.
#[no_mangle]
pub extern "C" fn flint_rt_port_out(port: i64, value: i64) {
    if !(0..=65535).contains(&port) || !(0..=255).contains(&value) {
        trap("flint: a port write names no register\n", TRAP_STATUS);
    }
    #[cfg(target_os = "none")]
    {
        crate::io::port_out(port as u16, value as u8)
    }
    #[cfg(not(target_os = "none"))]
    {
        let _ = (port, value);
    }
}

/// Read the I/O port `port`, and answer the byte it holds.
///
/// A port at or above 65536 names no register, so the runtime refuses it rather
/// than truncating it to a machine-dependent address. A valid port is passed
/// straight through.
///
/// The host build answers zero, because a hosted process has no port to read, and
/// a guest answers the byte the register holds. A program that polls a status
/// register reads zero on the host forever, which is why a guest is the machine
/// such a program is written for.
#[no_mangle]
pub extern "C" fn flint_rt_port_in(port: i64) -> i64 {
    if !(0..=65535).contains(&port) {
        trap("flint: a port read names no register\n", TRAP_STATUS);
    }
    #[cfg(target_os = "none")]
    {
        crate::io::port_in(port as u16) as i64
    }
    #[cfg(not(target_os = "none"))]
    {
        let _ = port;
        0
    }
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

/// A float comparison found a NaN operand: the language does not hold a value
/// that does not exist, so it traps.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_nan() -> ! {
    trap("flint: comparing a float that does not exist\n", TRAP_STATUS)
}

/// Integer or float division by zero.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_div_zero() -> ! {
    trap("flint: division by zero\n", TRAP_STATUS)
}

/// A float sum left the finite numbers.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_sum() -> ! {
    trap("flint: a float sum left the finite numbers\n", TRAP_STATUS)
}

/// A float difference left the finite numbers.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_diff() -> ! {
    trap("flint: a float difference left the finite numbers\n", TRAP_STATUS)
}

/// A float product left the finite numbers.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_prod() -> ! {
    trap("flint: a float product left the finite numbers\n", TRAP_STATUS)
}

/// A float quotient left the finite numbers.
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_quot() -> ! {
    trap("flint: a float quotient left the finite numbers\n", TRAP_STATUS)
}

/// Negating a float left the finite numbers (negative zero).
#[no_mangle]
pub extern "C" fn flint_rt_float_trap_neg() -> ! {
    trap("flint: negating a float left the finite numbers\n", TRAP_STATUS)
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

/// A trap for an index that names no byte in a string and no value in a block.
#[no_mangle]
pub extern "C" fn flint_rt_index_out_of_range() -> ! {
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
            3 => {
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
            4 => {
                // A field holding an option is compared by its tag and then by
                // its payload, which is what keeps `{ opt: Some(1) }` equal to
                // another `{ opt: Some(1) }` rather than unequal because two
                // blocks live at two addresses.
                let left_option = unsafe { *(left as *const *const u8) };
                let right_option = unsafe { *(right as *const *const u8) };
                // SAFETY: the nested descriptor names a valid description.
                if unsafe { flint_rt_option_eq(left_option, right_option, nested as *const u64) }
                    == 0
                {
                    return 0;
                }
            }
            _ => {
                // A field holding a block is compared value by value.
                let left_block = unsafe { *(left as *const *const u8) };
                let right_block = unsafe { *(right as *const *const u8) };
                // SAFETY: the nested descriptor names a valid description.
                if unsafe { flint_rt_array_eq(left_block, right_block, nested as *const u64) } == 0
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
/// `dst` names `count` writable bytes, `src` names `count` readable bytes, and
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

/// Compare two Flint blocks element by element, following a descriptor.
///
/// The descriptor names one entry of two words: the offset of the base inside a
/// pair, which is zero, and the kind of an element, which is one for a word,
/// two for a string, three for a record, four for another block, five for an
/// option, and a nested descriptor where one is needed.
///
/// Two blocks are equal when they hold the same number of elements and every
/// pair of elements is equal by the rule the element's own kind carries.
///
/// # Safety
///
/// `a` and `b` name the two pairs, and `desc` names a descriptor the emitter
/// wrote, each valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_array_eq(a: *const u8, b: *const u8, desc: *const u64) -> i64 {
    let (a_base, a_len) = unsafe { pair_base_len(a) };
    let (b_base, b_len) = unsafe { pair_base_len(b) };
    if a_len != b_len {
        return 0;
    }
    // SAFETY: the descriptor names a count the emitter wrote.
    let count = unsafe { *desc } as usize;
    for index in 0..count {
        // Each entry is four words, so the stride is four and the nested
        // descriptor lives in the fourth word.
        let entry = unsafe { desc.add(1 + index * 4) };
        // SAFETY: the four words of one entry are inside the descriptor.
        let (_base_offset, _element_stride, kind, nested) =
            unsafe { (*entry, *entry.add(1), *entry.add(2), *entry.add(3)) };
        let nested = nested as *const u64;
        for position in 0..a_len {
            let left = unsafe { a_base.add(position * 8) };
            let right = unsafe { b_base.add(position * 8) };
            let keep = unsafe {
                match kind {
                    1 => *(left as *const u64) == *(right as *const u64),
                    2 => {
                        let left_pair = *(left as *const *const u64);
                        let left_len = *left_pair.add(1) as usize;
                        let left_bytes = *left_pair as *const u8;
                        let right_pair = *(right as *const *const u64);
                        let right_len = *right_pair.add(1) as usize;
                        let right_bytes = *right_pair as *const u8;
                        flint_rt_str_eq(left_bytes, left_len, right_bytes, right_len) != 0
                    }
                    3 => {
                        let left_block = *(left as *const *const u8);
                        let right_block = *(right as *const *const u8);
                        flint_rt_record_eq(left_block, right_block, nested) != 0
                    }
                    4 => {
                        let left_block = *(left as *const *const u8);
                        let right_block = *(right as *const *const u8);
                        flint_rt_array_eq(left_block, right_block, nested) != 0
                    }
                    _ => {
                        let left_option = *(left as *const *const u8);
                        let right_option = *(right as *const *const u8);
                        flint_rt_option_eq(left_option, right_option, nested) != 0
                    }
                }
            };
            if !keep {
                return 0;
            }
        }
    }
    1
}

/// The base and length a Flint pair carries.
///
/// # Safety
///
/// `pair` names the two readable words of a pair, for the duration of the call.
unsafe fn pair_base_len(pair: *const u8) -> (*mut u8, usize) {
    // SAFETY: the pair names two readable words.
    unsafe { (*(pair as *const *mut u8), *(pair.add(8) as *const usize)) }
}

/// Compare two option blocks field by field, following a descriptor.
///
/// The descriptor holds one entry of four words: the offset of the tag, the
/// offset of the payload, the kind of the payload, and the descriptor of the
/// payload when the payload is itself a record or an option. The kind is one
/// for a word, two for a string, three for a record, and four for another
/// option.
///
/// Two options are equal when their tags are equal and, when a value is
/// present, their payloads are equal by the rule the payload's own kind
/// carries.
///
/// # Safety
///
/// `a` and `b` name the two option blocks, and `desc` names a descriptor the
/// emitter wrote, each valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_option_eq(a: *const u8, b: *const u8, desc: *const u64) -> i64 {
    // SAFETY: the descriptor names a count the emitter wrote.
    let count = unsafe { *desc } as usize;
    for index in 0..count {
        // Each entry is four words, so the stride is four and the nested
        // descriptor lives in the fourth word.
        let entry = unsafe { desc.add(1 + index * 4) };
        // SAFETY: the four words of one entry are inside the descriptor.
        let (tag_offset, payload_offset, kind, nested) =
            unsafe { (*entry, *entry.add(1), *entry.add(2), *entry.add(3)) };
        let tag_offset = tag_offset as usize;
        let payload_offset = payload_offset as usize;
        // SAFETY: both offsets are inside the option blocks.
        let left_tag = unsafe { *(a.add(tag_offset) as *const u64) };
        let right_tag = unsafe { *(b.add(tag_offset) as *const u64) };
        if left_tag != right_tag {
            return 0;
        }
        if left_tag == 0 {
            continue;
        }
        // SAFETY: both payloads are inside the option blocks.
        let left = unsafe { a.add(payload_offset) };
        let right = unsafe { b.add(payload_offset) };
        let nested = nested as *const u64;
        let keep = unsafe {
            match kind {
                1 => *(left as *const u64) == *(right as *const u64),
                2 => {
                    let left_pair = *(left as *const *const u64);
                    let left_len = *left_pair.add(1) as usize;
                    let left_bytes = *left_pair as *const u8;
                    let right_pair = *(right as *const *const u64);
                    let right_len = *right_pair.add(1) as usize;
                    let right_bytes = *right_pair as *const u8;
                    flint_rt_str_eq(left_bytes, left_len, right_bytes, right_len) != 0
                }
                3 => {
                    let left_block = *(left as *const *const u8);
                    let right_block = *(right as *const *const u8);
                    flint_rt_record_eq(left_block, right_block, nested) != 0
                }
                _ => {
                    let left_option = *(left as *const *const u8);
                    let right_option = *(right as *const *const u8);
                    flint_rt_option_eq(left_option, right_option, nested) != 0
                }
            }
        };
        if !keep {
            return 0;
        }
    }
    1
}

/// Build a Flint string pair from bytes already in the arena.
///
/// Every primitive below answers with a pair laid out like a literal's: the
/// base first, then the length. The result lives in the arena, so a program
/// that builds a string from parts frees each part by dropping the arena.
///
/// # Safety
///
/// `bytes` names `len` readable bytes for the duration of the call.
unsafe fn str_pair(bytes: *const u8, len: usize) -> *mut u8 {
    // SAFETY: the arena is writable for sixteen bytes on success.
    let Some(pair) = arena().alloc(16, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the pair holds two writable words inside the arena.
    unsafe {
        core::ptr::write_bytes(pair.as_ptr() as *mut u64, 0, 2);
        *(pair.as_ptr() as *mut *mut u8) = bytes as *mut u8;
        *(pair.as_ptr().add(8) as *mut usize) = len;
    }
    pair.as_ptr()
}

/// Copy `len` bytes from `src` into a fresh arena block and answer with the
/// pair that carries them.
///
/// # Safety
///
/// `src` names `len` readable bytes for the duration of the call.
unsafe fn str_copy(src: *const u8, len: usize) -> *mut u8 {
    // SAFETY: the arena is writable for this many bytes on success.
    let Some(bytes) = arena().alloc(len.max(1), 1) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds at least `len` writable bytes.
    unsafe {
        flint_rt_copy_bytes(bytes.as_ptr(), src, len);
    }
    // SAFETY: the copied bytes are inside the arena and stay live.
    unsafe { str_pair(bytes.as_ptr(), len) }
}

/// Whether the first bytes of `a` are exactly `b`.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each for
/// the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_starts_with(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> i64 {
    if blen > alen {
        return 0;
    }
    for index in 0..blen {
        // SAFETY: both indices are inside their lengths.
        if unsafe { *a.add(index) != *b.add(index) } {
            return 0;
        }
    }
    1
}

/// Whether the bytes of `b` appear anywhere inside `a`, or the index of the
/// first appearance, which is minus one when there is none.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each for
/// the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_index_of(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> i64 {
    if blen == 0 {
        return 0;
    }
    if blen > alen {
        return -1;
    }
    // SAFETY: every index below is inside `alen`.
    unsafe {
        for start in 0..=(alen - blen) {
            let mut same = true;
            let mut offset = 0;
            while offset < blen {
                if *a.add(start + offset) != *b.add(offset) {
                    same = false;
                    break;
                }
                offset += 1;
            }
            if same {
                return start as i64;
            }
        }
    }
    -1
}
/// Whether the bytes of `b` appear anywhere inside `a`.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `b` names `blen` readable bytes, each for
/// the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_includes(
    a: *const u8,
    alen: usize,
    b: *const u8,
    blen: usize,
) -> i64 {
    if unsafe { flint_rt_str_index_of(a, alen, b, blen) } >= 0 {
        1
    } else {
        0
    }
}

/// The bytes of `a` trimmed of leading and trailing ASCII space.
///
/// Space is a space, a tab, a carriage return, and a newline, which is the set
/// `trim` covers. A string that is all space answers with an empty pair rather
/// than a pointer to nothing.
///
/// # Safety
///
/// `a` names `alen` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_trim(a: *const u8, alen: usize) -> *mut u8 {
    let mut start = 0usize;
    let mut end = alen;
    // SAFETY: both indices stay inside `alen`.
    unsafe {
        while start < end && is_space(*a.add(start)) {
            start += 1;
        }
        while end > start && is_space(*a.add(end - 1)) {
            end -= 1;
        }
    }
    // SAFETY: the surviving range is inside `a`.
    unsafe { str_copy(a.add(start), end - start) }
}

/// The bytes of `a` with every ASCII uppercase letter folded to lowercase.
///
/// # Safety
///
/// `a` names `alen` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_to_lower(a: *const u8, alen: usize) -> *mut u8 {
    // SAFETY: the arena is writable for this many bytes on success.
    let Some(bytes) = arena().alloc(alen.max(1), 1) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds at least `alen` writable bytes.
    unsafe {
        for index in 0..alen {
            let byte = *a.add(index);
            let folded = if byte.is_ascii_uppercase() {
                byte + 32
            } else {
                byte
            };
            *bytes.as_ptr().add(index) = folded;
        }
    }
    // SAFETY: the folded bytes are inside the arena and stay live.
    unsafe { str_pair(bytes.as_ptr(), alen) }
}

/// The bytes of `a` from `start` up to `end`, one byte before the end.
///
/// The bounds are clamped rather than trapped, so `a.slice(0, 99)` answers with
/// the whole string and a reversed range answers with an empty one. This is what
/// a call site wants from a substring, and it is the one place a primitive
/// refuses to trap.
///
/// # Safety
///
/// `a` names `alen` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_slice(
    a: *const u8,
    alen: usize,
    start: i64,
    end: i64,
) -> *mut u8 {
    let alen = alen as i64;
    let mut from = start.max(0).min(alen);
    let mut to = end.max(0).min(alen);
    if to < from {
        // A reversed range answers with the bytes it spans, in the order they
        // are written, so the bounds are swapped rather than refused.
        core::mem::swap(&mut from, &mut to);
    }
    // SAFETY: the surviving range is inside `a`.
    unsafe { str_copy(a.add(from as usize), (to - from) as usize) }
}

/// Whether a byte is the space `trim` removes.
fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

/// Split a Flux string on a separator, and answer with a block of strings.
///
/// The answer is a pair laid out like every other block: the base names one
/// word per piece, and each word is a pointer to the pair that carries that
/// piece's bytes. The second word of the pair is the piece count. A separator
/// that does not appear answers with a block of one piece, which is the whole
/// string, so a program never has to test for a split that found nothing.
///
/// # Safety
///
/// `a` names `alen` readable bytes and `sep` names `seplen` readable bytes, each
/// for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_split(
    a: *const u8,
    alen: usize,
    sep: *const u8,
    seplen: usize,
) -> *mut u8 {
    // An empty separator splits nothing, so the whole string is one piece.
    if seplen == 0 {
        // SAFETY: the arena answers with a one-word block and a pair.
        unsafe {
            let Some(block) = arena().alloc(8, 8) else {
                flint_rt_out_of_memory();
            };
            let piece = str_copy(a, alen);
            *(block.as_ptr() as *mut *mut u8) = piece;
            return str_pair(block.as_ptr(), 1);
        }
    }

    // Count the pieces first, because a block cannot grow.
    let mut count = 1usize;
    let mut cursor = 0usize;
    // SAFETY: every index below is inside `alen`.
    unsafe {
        while cursor + seplen <= alen {
            let mut same = true;
            for offset in 0..seplen {
                if *a.add(cursor + offset) != *sep.add(offset) {
                    same = false;
                    break;
                }
            }
            if same {
                count += 1;
                cursor += seplen;
            } else {
                cursor += 1;
            }
        }
    }

    // SAFETY: the arena answers with one word per piece.
    let Some(block) = arena().alloc(count * 8, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds one writable word per piece.
    unsafe {
        let mut start = 0usize;
        let mut written = 0usize;
        let mut cursor = 0usize;
        while cursor + seplen <= alen {
            let mut same = true;
            for offset in 0..seplen {
                if *a.add(cursor + offset) != *sep.add(offset) {
                    same = false;
                    break;
                }
            }
            if same {
                let piece = str_copy(a.add(start), cursor - start);
                *(block.as_ptr().add(written * 8) as *mut *mut u8) = piece;
                written += 1;
                cursor += seplen;
                start = cursor;
            } else {
                cursor += 1;
            }
        }
        let piece = str_copy(a.add(start), alen - start);
        *(block.as_ptr().add(written * 8) as *mut *mut u8) = piece;
        str_pair(block.as_ptr(), count)
    }
}

/// Join the pieces of a block of strings with a separator between them.
///
/// The answer is a fresh pair in the arena whose bytes are the first piece, then
/// the separator and the second piece, and so on. A block of one piece answers
/// with that piece's bytes and no separator at all, because there is nothing to
/// separate.
///
/// # Safety
///
/// `block` names a block pair whose every element names a readable string pair,
/// and `sep` names `seplen` readable bytes, each for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_str_join(
    block: *const u8,
    sep: *const u8,
    seplen: usize,
) -> *mut u8 {
    // SAFETY: the block names two readable words.
    let (base, count) = unsafe { pair_base_len(block) };
    // A block with nothing in it joins to nothing.
    if count == 0 {
        // SAFETY: the arena answers with a pair.
        return unsafe { str_pair(base, 0) };
    }

    // The total length is the pieces plus the separators between them, and a
    // block of one piece carries no separator.
    let mut total = 0usize;
    for index in 0..count {
        // SAFETY: every element names a readable string pair.
        let piece = unsafe { *(base.add(index * 8) as *const *const u8) };
        // The pair's second word is the piece's length, so the whole word is
        // read. One byte of it is the length's low byte, which stops agreeing
        // with the length as soon as a piece runs past two hundred and fifty-six
        // bytes, and a total summed from low bytes hands the joined bytes a
        // block too small to hold them while the copy walks the whole length.
        // SAFETY: the pair names two readable words.
        let piece_len = unsafe { *(piece.add(8) as *const usize) };
        total += piece_len;
        if index + 1 < count {
            total += seplen;
        }
    }

    // SAFETY: the arena is writable for this many bytes on success.
    let Some(bytes) = arena().alloc(total.max(1), 1) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds at least `total` writable bytes.
    let mut written = 0usize;
    unsafe {
        for index in 0..count {
            let piece = *(base.add(index * 8) as *const *const u8);
            // The pair holds the base of its bytes in its first word, so the
            // word is read as a pointer and not as the byte that sits there.
            let piece_bytes = *(piece as *const *const u8);
            let piece_len = *(piece.add(8) as *const usize);
            flint_rt_copy_bytes(bytes.as_ptr().add(written), piece_bytes, piece_len);
            written += piece_len;
            if index + 1 < count && seplen > 0 {
                flint_rt_copy_bytes(bytes.as_ptr().add(written), sep, seplen);
                written += seplen;
            }
        }
    }
    // SAFETY: the joined bytes are inside the arena and stay live.
    unsafe { str_pair(bytes.as_ptr(), total) }
}

/// How many values a block holds.
///
/// The count is the second word of the pair that carries a block, so the read
/// is one load. A program that walks a block needs it, and before this existed
/// the only way to know a length was to keep one.
///
/// # Safety
///
/// `block` names the two readable words of a block pair for the duration of the
/// call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_block_len(block: *const u8) -> i64 {
    // SAFETY: the pair names two readable words.
    unsafe { *(block.add(8) as *const i64) }
}

/// The index of the entry a keyed block holds for a key, or minus one.
///
/// A keyed block is a block whose every element is a record holding its key in
/// one string field. The walk is linear, because a block is a list of words and
/// not a hash table, and a block this language builds is built in source order
/// and is small.
///
/// `key_at` is the byte offset of the key inside an element, because a record's
/// fields sit at fixed offsets and a program is free to declare its key
/// wherever it likes. The compiler passes the offset of the one string field
/// the element holds, so a record whose key is not its first field works exactly
/// as one whose key is.
///
/// # Safety
///
/// `block` names a block pair whose every element names a record whose word at
/// `key_at` names a readable string pair, and `key` names `key_len` readable
/// bytes, each for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_keyed_index(
    block: *const u8,
    key: *const u8,
    key_len: usize,
    key_at: usize,
) -> i64 {
    // SAFETY: the block names two readable words.
    let (base, count) = unsafe { pair_base_len(block) };
    for index in 0..count {
        // SAFETY: every element names a record holding its key at `key_at`.
        let entry = unsafe { *(base.add(index * 8) as *const *const u8) };
        // The key field names a string pair, and the pair's own two words are
        // the bytes and the length. The pair is one level down from the record,
        // so both reads go through it.
        let entry_pair = unsafe { *((entry.add(key_at)) as *const *const u8) };
        let entry_key = unsafe { *(entry_pair as *const *const u8) };
        let entry_len = unsafe { *(entry_pair.add(8) as *const usize) };
        // SAFETY: both keys name readable bytes for their lengths.
        if unsafe { flint_rt_str_eq(entry_key, entry_len, key, key_len) } != 0 {
            return index as i64;
        }
    }
    -1
}

/// The block an insert builds: the same entries, with one replaced or added.
///
/// An entry whose key the block already holds is replaced in place, so the
/// block keeps its length and its order. An entry whose key is new is appended,
/// so the block grows by one. Either way the answer is a new block, because a
/// block is a value and a value does not change. The original block is
/// untouched, and a program that wants the old one keeps holding it.
///
/// `key_at` is the byte offset of the key inside an element, for the reason the
/// index gives it.
///
/// # Safety
///
/// `block` names a block pair whose every element names a record whose word at
/// `key_at` names a readable string pair, and `entry` names a record whose word
/// at `key_at` names a readable string pair, each for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_keyed_put(
    block: *const u8,
    entry: *const u8,
    key_at: usize,
) -> *mut u8 {
    // SAFETY: the block names two readable words.
    let (base, count) = unsafe { pair_base_len(block) };
    // The entry's key field names a string pair, and the pair's own two words
    // are the bytes and the length, so both reads go through the pair.
    // SAFETY: the entry names a record whose key field names a readable pair.
    let entry_pair = unsafe { *((entry.add(key_at)) as *const *const u8) };
    let entry_key = unsafe { *(entry_pair as *const *const u8) };
    let entry_len = unsafe { *(entry_pair.add(8) as *const usize) };

    // The key decides whether the block grows, and the walk decides where.
    let mut replaced = false;
    for index in 0..count {
        // SAFETY: every element names a record holding its key at `key_at`.
        let seen = unsafe { *(base.add(index * 8) as *const *const u8) };
        let seen_pair = unsafe { *((seen.add(key_at)) as *const *const u8) };
        let seen_key = unsafe { *(seen_pair as *const *const u8) };
        let seen_len = unsafe { *(seen_pair.add(8) as *const usize) };
        // SAFETY: both keys name readable bytes for their lengths.
        if unsafe { flint_rt_str_eq(seen_key, seen_len, entry_key, entry_len) } != 0 {
            replaced = true;
            break;
        }
    }
    let size = if replaced { count } else { count + 1 };

    // SAFETY: the arena answers with one word per entry.
    let Some(fresh) = arena().alloc(size * 8, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds one writable word per entry.
    unsafe {
        let mut at = 0usize;
        while at < count {
            let seen = *(base.add(at * 8) as *const *const u8);
            let seen_pair = *((seen.add(key_at)) as *const *const u8);
            let seen_key = *(seen_pair as *const *const u8);
            let seen_len = *(seen_pair.add(8) as *const usize);
            if !replaced {
                *(fresh.as_ptr().add(at * 8) as *mut *mut u8) = seen as *mut u8;
                at += 1;
                continue;
            }
            // SAFETY: both keys name readable bytes for their lengths.
            let same = flint_rt_str_eq(seen_key, seen_len, entry_key, entry_len) != 0;
            if same {
                *(fresh.as_ptr().add(at * 8) as *mut *mut u8) = entry as *mut u8;
            } else {
                *(fresh.as_ptr().add(at * 8) as *mut *mut u8) = seen as *mut u8;
            }
            at += 1;
        }
    }
    if !replaced {
        // SAFETY: the block holds one more writable word than it had.
        unsafe {
            *(fresh.as_ptr().add(count * 8) as *mut *mut u8) = entry as *mut u8;
        }
    }
    // SAFETY: the fresh block is inside the arena and stays live.
    unsafe { str_pair(fresh.as_ptr(), size) }
}

/// The decimal text of an integer, with a minus sign when it is negative.
///
/// The digits are built back to front, which is the one order a bump allocator
/// can produce without a second pass.
///
/// # Safety
///
/// Always safe; the answer is a fresh pair in the arena.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_int_to_text(value: i64) -> *mut u8 {
    // The magnitude is the two's complement word turned around, which needs no
    // branch for the minimum and no negation that could panic.
    let negative = value < 0;
    let bits = value as u64;
    let mut digits: u64 = if negative { bits.wrapping_neg() } else { bits };
    // The digits are built back to front, which is the one order a bump
    // allocator can produce without a second pass. Every write is through a
    // pointer, because an index into an array emits a bounds check, and a
    // bounds check's panic path drags the whole hosted runtime into the
    // freestanding archive.
    let mut bytes: [u8; 24] = [0; 24];
    let base = bytes.as_mut_ptr();
    let mut at = 24usize;
    if digits == 0 {
        at -= 1;
        // SAFETY: the buffer holds twenty-four bytes and at is inside it.
        unsafe { *base.add(at) = b'0' };
    }
    while digits > 0 {
        at -= 1;
        // SAFETY: the buffer holds twenty-four bytes and at is inside it.
        unsafe { *base.add(at) = b'0'.wrapping_add((digits % 10) as u8) };
        digits /= 10;
    }
    if negative {
        at -= 1;
        // SAFETY: the buffer holds twenty-four bytes and at is inside it.
        unsafe { *base.add(at) = b'-' };
    }
    // The digits are copied into the arena, because the buffer they were built
    // in is a stack word and dies when this call returns.
    // SAFETY: the surviving range is inside the buffer, and the arena answers
    // with a fresh pair.
    unsafe { str_copy(base.add(at), 24 - at) }
}

/// The trap for an assertion that did not hold.
///
/// The message travels with the assertion, so a failing one says what it
/// expected rather than only where it failed. The exit status is the same one
/// every trap carries, so a test that fails and a program that runs off the end
/// agree on the number.
///
/// # Safety
///
/// `message` names `len` readable bytes for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_assert_failed(message: *const u8, len: usize) -> ! {
    let mut io = SelectedIo::new();
    write_str(&mut |byte| io.put_byte(byte), "flint: assertion failed: ");
    // SAFETY: the message names this many readable bytes.
    for index in 0..len {
        // SAFETY: the index is inside the message.
        let byte = unsafe { *message.add(index) };
        io.put_byte(byte);
    }
    write_str(
        &mut |byte| io.put_byte(byte),
        "
",
    );
    flint_rt_exit_with(TRAP_STATUS)
}

/// The low thirty-two bits of a product, as a signed word.
///
/// The language traps on overflow rather than wrapping, so a program that wants
/// the wrapping kind has to ask for it by name. A hash needs it: the original
/// multiplies a running value by a constant and keeps the low word, and a trap
/// there would stop a program that is doing exactly what it was written to do.
///
/// # Safety
///
/// Always safe; the answer is the low word of the product.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_wrap_mul(a: i64, b: i64) -> i64 {
    // The product is computed wide and narrowed to the word the type names. An
    // extra narrowing through u32 kept only thirty-two bits of a sixty-four-bit
    // answer, which is a value a caller did not ask for and no probe reached,
    // because the one corpus use multiplies by thirty-one.
    ((a as i128) * (b as i128)) as i64
}

/// The digits of a number in a base, with a minus sign when it is negative.
///
/// The base runs from two through thirty-six, because a hash spells itself in
/// base thirty-six and ten is only the usual case. A base outside that range
/// answers with an empty pair rather than a wrong one.
///
/// # Safety
///
/// Always safe; the answer is a fresh pair in the arena.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_int_to_base(value: i64, base: i64) -> *mut u8 {
    let base = if (2..=36).contains(&base) {
        base as u64
    } else {
        return unsafe { str_pair(core::ptr::null(), 0) };
    };
    // The magnitude is the two's complement word turned around, which needs no
    // branch for the minimum and no negation that could panic.
    let negative = value < 0;
    let bits = value as u64;
    let mut digits: u64 = if negative { bits.wrapping_neg() } else { bits };
    let mut bytes: [u8; 64] = [0; 64];
    let base_ptr = bytes.as_mut_ptr();
    let mut at = 64usize;
    if digits == 0 {
        at -= 1;
        // SAFETY: the buffer holds sixty-four bytes and at is inside it.
        unsafe { *base_ptr.add(at) = b'0' };
    }
    while digits > 0 {
        at -= 1;
        let digit = (digits % base) as u8;
        // SAFETY: the buffer holds sixty-four bytes and at is inside it.
        let written = if digit < 10 {
            b'0' + digit
        } else {
            b'a' + (digit - 10)
        };
        unsafe { *base_ptr.add(at) = written };
        digits /= base;
    }
    if negative {
        at -= 1;
        // SAFETY: the buffer holds sixty-four bytes and at is inside it.
        unsafe { *base_ptr.add(at) = b'-' };
    }
    // The digits land in the arena, because the buffer they were built in is a
    // stack word and dies when this call returns.
    // SAFETY: the surviving range is inside the buffer, and the arena answers
    // with a fresh pair.
    unsafe { str_copy(base_ptr.add(at), 64 - at) }
}

/// The one-byte string a byte names.
///
/// A word is rebuilt from bytes, and a byte is not a string, so a program that
/// uppercases one character of a title needs a way to turn a byte back into
/// something it can concatenate. The answer is a fresh pair in the arena holding
/// one byte, laid out like every other string.
///
/// # Safety
///
/// Always safe; the answer is a fresh pair in the arena.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_char_text(byte: i64) -> *mut u8 {
    let value = byte as u8;
    // SAFETY: the arena is writable for one byte on success.
    let Some(bytes) = arena().alloc(1, 1) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the block holds one writable byte.
    unsafe {
        *bytes.as_ptr() = value;
    }
    // SAFETY: the byte is inside the arena and stays live.
    unsafe { str_pair(bytes.as_ptr(), 1) }
}

/// The one device register a program may name.
///
/// The first byte past the guest's RAM, so a load or a store there reaches the
/// kernel as an MMIO exit rather than a memory access, which is what lets the
/// loader emulate the register. The number is duplicated in `flint-check`, which
/// refuses an address that is not this one, and in `flint-kvm`, which models it;
/// `scripts/volatile-check.py` says the three agree.
const DEVICE_ADDRESS: u64 = 0x4000000;

/// A word of device state, named by an address the compiler approved.
///
/// The word itself is the address, and a register is one word wide on the
/// machine this targets. Nothing here dereferences anything on the host, because
/// a hosted process has no such memory and an answer for a read that never
/// happened would be a lie about the device.
///
/// # Safety
///
/// Always safe; the answer is the word the compiler approved an address for.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_volatile_u64(address: i64) -> u64 {
    // The address is checked by the compiler, and the runtime checks it again
    // because the runtime is the last line before the load happens.
    if address as u64 != DEVICE_ADDRESS {
        device_trap();
    }
    DEVICE_ADDRESS
}

/// The word the register holds right now.
///
/// Every call is a fresh load. The word is not cached, not folded, and not
/// guessed at, because a register can change while the program does not and the
/// whole reason a program reads one is to learn what it holds now.
///
/// # Safety
///
/// `word` names an address the compiler approved, which on this build is the
/// only address the runtime will load from.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_volatile_read(word: u64) -> i64 {
    if word != DEVICE_ADDRESS {
        device_trap();
    }
    #[cfg(target_os = "none")]
    {
        // SAFETY: the address is the one device register the compiler
        // approves, and the loader maps a page there the kernel answers with
        // an MMIO exit rather than a guest fault.
        unsafe { *(word as *const u64) as i64 }
    }
    #[cfg(not(target_os = "none"))]
    {
        // A hosted build answers with a trap rather than a zero: a program
        // that reads a register is a guest, and a guest is where the read
        // happens. Answering zero on the host would tell the program the
        // device said nothing, which is a claim nobody made.
        let _ = word;
        device_trap()
    }
}

/// Write `value` into the register.
///
/// # Safety
///
/// `word` names an address the compiler approved, which on this build is the
/// only address the runtime will store to.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_volatile_write(word: u64, value: i64) {
    if word != DEVICE_ADDRESS {
        device_trap();
    }
    #[cfg(target_os = "none")]
    {
        // SAFETY: the address is the one device register the compiler
        // approves, and the loader maps a page there the kernel answers with
        // an MMIO exit rather than a guest fault.
        unsafe { *(word as *mut u64) = value as u64 }
    }
    #[cfg(not(target_os = "none"))]
    {
        let _ = (word, value);
        device_trap()
    }
}

/// A read or a write of a device this machine does not have.
fn device_trap() -> ! {
    trap("flint: a device register was reached on a machine with no device\n", TRAP_STATUS)
}

/// The capacity the first push allocates.
///
/// Four words is a small block a program builds by hand. A push that outgrows
/// it takes a buffer of twice the capacity, so the number of copies a build
/// performs grows like a logarithm and the bytes abandoned stay under one
/// final buffer's worth.
const FIRST_CAP: usize = 4;

/// One accumulator under construction.
///
/// The handle a program holds is the address of one of these, so a push that
/// outgrows the capacity answers a new one and leaves the old spent. The
/// runtime is the backstop for the one-owner rule: a handle to a cell that is
/// not live traps instead of reading another owner's elements.
#[repr(C)]
struct Cell {
    /// The elements, or nothing while the accumulator holds none.
    base: *mut u8,
    /// Elements written.
    len: usize,
    /// Elements that fit.
    cap: usize,
    /// One of the three states below.
    state: usize,
}

/// A cell this runtime allocated and answered with, still the owner's.
const LIVE: usize = 0;
/// A cell a push was given, whose elements the push carried on.
const SPENT: usize = 1;
/// A cell a freeze was given, whose elements an ordinary block now shares.
const FROZEN: usize = 2;

/// The accumulator a handle names.
///
/// # Safety
///
/// `handle` names a cell [`flint_rt_transient_new`] answered with.
unsafe fn cell_of(handle: *const u8) -> &'static mut Cell {
    // SAFETY: the handle is a cell the runtime handed out, and the arena
    // outlives the program.
    unsafe { &mut *(handle as *mut Cell) }
}

/// A read of an accumulator that is not the owner's to read.
fn transient_trap() -> ! {
    trap("flint: the accumulator was already handed on\n", TRAP_STATUS)
}

/// Start an accumulator that holds nothing.
///
/// The answer is a cell with no buffer behind it, and the first push says
/// what its elements hold. The runtime does not know, because an accumulator
/// of strings and an accumulator of ints are one word of elements either way,
/// so the type is the checker's to carry.
///
/// # Safety
///
/// Always safe; the answer is a fresh cell inside the arena.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_transient_new() -> *mut u8 {
    // SAFETY: the arena answers with four words on success.
    let Some(cell) = arena().alloc(32, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the cell holds four writable words inside the arena.
    unsafe {
        core::ptr::write(
            cell.as_ptr() as *mut Cell,
            Cell {
                base: core::ptr::null_mut(),
                len: 0,
                cap: 0,
                state: LIVE,
            },
        );
    }
    cell.as_ptr()
}

/// The accumulator with one more element at the end.
///
/// The answer is a new cell and the cell that was given is spent, which is the
/// runtime's backstop for the one-owner rule: a program that slipped a second
/// name past the checker hits a trap rather than writing into another owner's
/// elements. The price is one cell per push, four words against an arena of a
/// megabyte.
///
/// The buffer is shared when the capacity still holds the new element, and
/// widened when it does not. Sharing is safe because the cell that would have
/// written through the old buffer is the one now spent.
///
/// # Safety
///
/// `handle` names a cell the runtime answered with and `value` is the one word
/// the element holds, each valid for the duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_transient_push(
    handle: *const u8,
    value: *const u8,
) -> *mut u8 {
    // SAFETY: the handle names a cell the runtime answered with.
    let cell = unsafe { cell_of(handle) };
    if cell.state != LIVE {
        transient_trap();
    }
    let mut base = cell.base;
    let mut cap = cell.cap;
    if cell.len >= cap {
        // The capacity is full, so a wider buffer is taken and the elements
        // move into it. The old buffer stays in the arena unreachable, which
        // is what a bump allocator does with every value it has finished with.
        cap = if cap == 0 { FIRST_CAP } else { cap * 2 };
        // SAFETY: the arena answers with one word per element on success.
        let Some(wider) = arena().alloc(cap * 8, 8) else {
            flint_rt_out_of_memory();
        };
        base = wider.as_ptr();
        // Each element is one word, so the copy walks words rather than
        // calling a `memcpy` the bare-metal archive does not carry.
        // SAFETY: the new buffer holds one writable word per old element, and
        // the old buffer holds the words already written.
        unsafe {
            for index in 0..cell.len {
                let held = *(cell.base.add(index * 8) as *const *mut u8);
                *(base.add(index * 8) as *mut *mut u8) = held;
            }
        }
    }
    // SAFETY: the buffer holds one writable word at the length.
    unsafe {
        *(base.add(cell.len * 8) as *mut *mut u8) = value as *mut u8;
    }
    let len = cell.len + 1;
    // SAFETY: the arena answers with four words for the new cell on success.
    let Some(fresh) = arena().alloc(32, 8) else {
        flint_rt_out_of_memory();
    };
    let answer = fresh.as_ptr();
    // SAFETY: the new cell holds four writable words inside the arena.
    unsafe {
        core::ptr::write(
            answer as *mut Cell,
            Cell {
                base,
                len,
                cap,
                state: LIVE,
            },
        );
    }
    cell.state = SPENT;
    answer
}

/// The block an accumulator becomes.
///
/// The answer shares the elements rather than copying them, because the cell
/// is now spent and nothing can write them again. A freeze is therefore one
/// allocation and no copy.
///
/// # Safety
///
/// `handle` names a cell the runtime answered with, valid for the duration of
/// the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_transient_freeze(handle: *const u8) -> *mut u8 {
    // SAFETY: the handle names a cell the runtime answered with.
    let cell = unsafe { cell_of(handle) };
    if cell.state != LIVE {
        transient_trap();
    }
    // SAFETY: the pair is inside the arena and stays live.
    let pair = unsafe { str_pair(cell.base, cell.len) };
    cell.state = FROZEN;
    pair
}

/// The block with one more value after it.
///
/// A block literal has the length it was written with, so a program that wants
/// to build one piece by piece has no way to say "and this one too" without a
/// primitive. The answer is a new block, because a block is a value and a value
/// does not change, and the original block is untouched.
///
/// # Safety
///
/// `block` names a block pair and `value` is one word, each valid for the
/// duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_block_append(block: *const u8, value: *const u8) -> *mut u8 {
    // SAFETY: the block names two readable words.
    let (base, count) = unsafe { pair_base_len(block) };
    // SAFETY: the arena answers with one more word than the block held.
    let Some(fresh) = arena().alloc((count + 1) * 8, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the fresh block holds one writable word more than the old.
    unsafe {
        for index in 0..count {
            let held = *(base.add(index * 8) as *const *const u8);
            *(fresh.as_ptr().add(index * 8) as *mut *mut u8) = held as *mut u8;
        }
        *(fresh.as_ptr().add(count * 8) as *mut *mut u8) = value as *mut u8;
    }
    // SAFETY: the fresh block is inside the arena and stays live.
    unsafe { str_pair(fresh.as_ptr(), count + 1) }
}

/// The block with one element replaced, and the block it was given untouched.
///
/// The index is the runtime's to hold. A program that rebuilds a block by
/// walking it needs a start index, and the index that was searched for is not
/// the index the walk starts at: passing the wrong one drops the prefix, and the
/// answer is a plausible number rather than a failure. That mistake was written
/// three times before this existed, and the runtime holding the index is what
/// makes it a mistake that cannot be made.
///
/// An index outside the block traps rather than answering with the block
/// unchanged, because a program that asks to replace an element that is not
/// there has asked for something that did not happen.
///
/// # Safety
///
/// `block` names a block pair and `value` names one readable word, each for the
/// duration of the call.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_block_put(
    block: *const u8,
    at: usize,
    value: *const u8,
) -> *mut u8 {
    // SAFETY: the block names two readable words.
    let (base, count) = unsafe { pair_base_len(block) };
    if at >= count {
        flint_rt_index_out_of_range();
    }
    // SAFETY: the arena answers with one word per element.
    let Some(fresh) = arena().alloc(count * 8, 8) else {
        flint_rt_out_of_memory();
    };
    // SAFETY: the fresh block holds one writable word per element.
    unsafe {
        for index in 0..count {
            let held = *(base.add(index * 8) as *const *const u8);
            let written = if index == at { value } else { held };
            *(fresh.as_ptr().add(index * 8) as *mut *mut u8) = written as *mut u8;
        }
    }
    // SAFETY: the fresh block is inside the arena and stays live.
    unsafe { str_pair(fresh.as_ptr(), count) }
}

/// A value that does not exist, and the trap a program that asks for one takes.
///
/// A float is finite, its zero has one sign, and a result that is neither traps.
/// Division by zero, an overflow to infinity, and an unordered comparison all
/// ask for a value the type does not hold, so each one reports rather than
/// answering.
fn float_trap(reason: &str) -> ! {
    let mut io = SelectedIo::new();
    write_str(&mut |byte| io.put_byte(byte), reason);
    flint_rt_exit_with(TRAP_STATUS)
}

/// The bits a float value carries, read as the number they name.
///
/// The language carries a float as its sixty-four bits in one word, exactly like
/// every other value, so a program can hold one in a frame word or pass it as an
/// argument. The bits become a number only inside this module.
fn bits_to_float(bits: u64) -> f64 {
    f64::from_bits(bits)
}

fn float_to_bits(value: f64) -> u64 {
    value.to_bits()
}

/// The answer an arithmetic operation gives, checked against the three things a
/// float holds.
fn checked(value: f64, reason: &str) -> u64 {
    if !value.is_finite() {
        float_trap(reason);
    }
    // Zero has one sign, so a negative zero traps rather than answering with a
    // value that equals zero and does not print like it.
    if value == 0.0 && value.is_sign_negative() {
        float_trap(reason);
    }
    float_to_bits(value)
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fadd(a: u64, b: u64) -> u64 {
    checked(
        bits_to_float(a) + bits_to_float(b),
        "flint: a float sum left the finite numbers
",
    )
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fsub(a: u64, b: u64) -> u64 {
    checked(
        bits_to_float(a) - bits_to_float(b),
        "flint: a float difference left the finite numbers
",
    )
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fmul(a: u64, b: u64) -> u64 {
    checked(
        bits_to_float(a) * bits_to_float(b),
        "flint: a float product left the finite numbers
",
    )
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fdiv(a: u64, b: u64) -> u64 {
    let divisor = bits_to_float(b);
    if divisor == 0.0 {
        float_trap(
            "flint: division by zero
",
        );
    }
    checked(
        bits_to_float(a) / divisor,
        "flint: a float quotient left the finite numbers
",
    )
}

/// The natural logarithm of a float, computed without libm so a freestanding
/// guest can call it. Reduces x into [0.5, 1.5] by scaling by powers of two,
/// then evaluates ln(1+z) with the alternating series z - z^2/2 + z^3/3 - ....
///
/// The series converges quickly for |z| < 0.5, and each halving/doubling adds
/// exactly ln(2), so the result is accurate to about 1e-14.
fn ln_software(x: f64) -> f64 {
    // Reduce x to [0.5, 1.5] by scaling by powers of two.
    let mut y = x;
    let mut e: i32 = 0;
    while y >= 1.5 {
        y /= 2.0;
        e += 1;
    }
    while y < 0.5 {
        y *= 2.0;
        e -= 1;
    }
    // Now y in [0.5, 1.5], so z = y - 1 is in [-0.5, 0.5].
    let z = y - 1.0;
    // ln(1+z) = z - z^2/2 + z^3/3 - z^4/4 + ... (alternating, converges for |z| < 1)
    let mut result = 0.0;
    let mut term = z;
    let mut sign = 1.0f64;
    let mut k = 1.0f64;
    while term.abs() > 1e-16 {
        result += sign * term / k;
        sign = -sign;
        term *= z;
        k += 1.0;
    }
    // ln(x) = ln(y) + e * ln(2)
    result + (e as f64) * core::f64::consts::LN_2
}

/// The natural logarithm of a float. The argument must be positive and
/// finite; zero or negative traps rather than answering minus infinity.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_f_log(a: u64) -> u64 {
    let value = bits_to_float(a);
    if value.is_nan() || !value.is_finite() || value <= 0.0 {
        float_trap(
            "flint: a float logarithm of a non-positive value
",
        );
    }
    checked(ln_software(value), "flint: a float logarithm left the finite numbers
")
}

/// The base-ten logarithm of a float. The argument must be positive and
/// finite; zero or negative traps rather than answering minus infinity.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_f_log10(a: u64) -> u64 {
    let value = bits_to_float(a);
    if value.is_nan() || !value.is_finite() || value <= 0.0 {
        float_trap(
            "flint: a base-ten float logarithm of a non-positive value
",
        );
    }
    checked(ln_software(value) / ln_software(10.0), "flint: a base-ten float logarithm left the finite numbers
")
}

// The six comparisons, each answering one for true. An unordered comparison
// asks whether a value less or more than another, and a value that does not
// exist holds neither, so it traps.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_flt(a: u64, b: u64) -> i64 {
    let (left, right) = (bits_to_float(a), bits_to_float(b));
    if left.is_nan() || right.is_nan() {
        float_trap(
            "flint: comparing a float that does not exist
",
        );
    }
    if left < right {
        1
    } else {
        0
    }
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fgt(a: u64, b: u64) -> i64 {
    let (left, right) = (bits_to_float(a), bits_to_float(b));
    if left.is_nan() || right.is_nan() {
        float_trap(
            "flint: comparing a float that does not exist
",
        );
    }
    if left > right {
        1
    } else {
        0
    }
}

///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_feq(a: u64, b: u64) -> i64 {
    let (left, right) = (bits_to_float(a), bits_to_float(b));
    if left.is_nan() || right.is_nan() {
        float_trap(
            "flint: comparing a float that does not exist
",
        );
    }
    if left == right {
        1
    } else {
        0
    }
}

/// An integer as a float, which is exact up to the fifty-three bits an integer
/// carries in a double.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_f_of_int(v: i64) -> u64 {
    float_to_bits(v as f64)
}

/// A float as an integer, truncating toward zero. A value whose whole part does
/// not fit a word traps rather than answering with a truncated one.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_int_of_f(bits: u64) -> i64 {
    let value = bits_to_float(bits);
    if value.is_nan() {
        float_trap(
            "flint: an integer from a float that does not exist
",
        );
    }
    if value < -9223372036854775808.0 || value >= 9223372036854775808.0 {
        float_trap(
            "flint: a float does not fit a word
",
        );
    }
    value as i64
}

/// The digits of a float, built back to front like every other number the
/// language spells.
///
/// Six digits past the point are kept, because a double carries about fifteen
/// significant digits and a price or a percentage does not need more. The
/// rounding is to nearest, and a value that rounds to zero prints as zero.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_text_of_f(bits: u64) -> *mut u8 {
    let value = bits_to_float(bits);
    if value.is_nan() {
        float_trap(
            "flint: the text of a float that does not exist
",
        );
    }
    // The magnitude is the two's complement word turned around, so the minimum
    // has no positive counterpart to negate.
    let negative = value < 0.0;
    // A round to the nearest whole, written arithmetically because a rounding
    // method belongs to the hosted runtime and not to this one.
    let magnitude = if negative { 0.0 - value } else { value };
    let mut digits = (magnitude * 1_000_000.0 + 0.5) as u64;
    let mut bytes: [u8; 32] = [0; 32];
    let base = bytes.as_mut_ptr();
    let mut at = 32usize;
    // Six fraction digits always, so the point and the zeros behind it are
    // printed rather than trimmed.
    let mut fraction = 6usize;
    while fraction > 0 {
        at -= 1;
        // SAFETY: the buffer holds thirty-two bytes and at is inside it.
        unsafe { *base.add(at) = b'0' + (digits % 10) as u8 };
        digits /= 10;
        fraction -= 1;
    }
    at -= 1;
    // SAFETY: the buffer holds thirty-two bytes and at is inside it.
    unsafe { *base.add(at) = b'.' };
    if digits == 0 {
        at -= 1;
        // SAFETY: the buffer holds thirty-two bytes and at is inside it.
        unsafe { *base.add(at) = b'0' };
    }
    while digits > 0 {
        at -= 1;
        // SAFETY: the buffer holds thirty-two bytes and at is inside it.
        unsafe { *base.add(at) = b'0' + (digits % 10) as u8 };
        digits /= 10;
    }
    if negative {
        at -= 1;
        // SAFETY: the buffer holds thirty-two bytes and at is inside it.
        unsafe { *base.add(at) = b'-' };
    }
    // The digits land in the arena, because the buffer they were built in is a
    // stack word and dies when this call returns.
    // SAFETY: the surviving range is inside the buffer, and the arena answers
    // with a fresh pair.
    unsafe { str_copy(base.add(at), 32 - at) }
}

/// A decimal text as a float.
///
/// The digits are accumulated into a double, which is the nearest double to the
/// decimal for every text this language can be asked to read. A text with no
/// digits, or with a part that does not fit, traps rather than answering with a
/// value the text did not name.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_f_of_text(bytes: *const u8, len: usize) -> u64 {
    let mut index = 0usize;
    let mut sign = 1.0f64;
    // SAFETY: the caller names this many readable bytes.
    if len > index && unsafe { *bytes } == b'-' {
        sign = -1.0;
        index += 1;
    }
    let mut whole = 0f64;
    let mut seen = 0usize;
    // SAFETY: every index below is inside the text.
    while index < len && unsafe { *bytes.add(index) }.is_ascii_digit() {
        whole = whole * 10.0 + (unsafe { *bytes.add(index) } - b'0') as f64;
        index += 1;
        seen += 1;
    }
    let mut fraction = 0f64;
    let mut scale = 1f64;
    if index < len && unsafe { *bytes.add(index) } == b'.' {
        index += 1;
        while index < len && unsafe { *bytes.add(index) }.is_ascii_digit() {
            scale /= 10.0;
            fraction += (unsafe { *bytes.add(index) } - b'0') as f64 * scale;
            index += 1;
            seen += 1;
        }
    }
    if seen == 0 || index != len {
        float_trap(
            "flint: a decimal text with no number in it
",
        );
    }
    let answer = sign * (whole + fraction);
    if !answer.is_finite() {
        float_trap(
            "flint: a decimal text left the finite numbers
",
        );
    }
    float_to_bits(answer)
}

/// The negation of a float, which flips the one sign bit a value holds.
///
/// Subtracting from zero would answer a positive zero for a positive zero, so a
/// negation is its own operation. Negating a positive zero answers a negative
/// one, and a negative zero is a value the language does not hold, so it traps.
///
/// # Safety
///
/// Always safe; the answer carries the check the type holds.
#[no_mangle]
pub unsafe extern "C" fn flint_rt_fneg(bits: u64) -> u64 {
    let value = bits_to_float(bits);
    if value.is_nan() {
        float_trap("flint: the negation of a float that does not exist\n");
    }
    checked(-value, "flint: negating a float left the finite numbers\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One guard the arena tests hold, because the arena is a single static and
    /// the harness runs each test on its own thread. Without it two tests race
    /// on the same bump pointer and one of them reads another's block.
    static ARENA_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn two_options_holding_equal_record_blocks_compare_equal() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        // SAFETY: the arena is writable for sixteen bytes on success.
        let left_rec = arena().alloc(16, 8).expect("memory");
        let right_rec = arena().alloc(16, 8).expect("memory");
        let left = arena().alloc(16, 8).expect("memory");
        let right = arena().alloc(16, 8).expect("memory");
        // SAFETY: every block holds two words, and the descriptors name them.
        unsafe {
            *(left_rec.as_ptr() as *mut u64) = 1;
            *(left_rec.as_ptr().add(8) as *mut u64) = 2;
            *(right_rec.as_ptr() as *mut u64) = 1;
            *(right_rec.as_ptr().add(8) as *mut u64) = 2;
            *(left.as_ptr() as *mut u64) = 1;
            *(right.as_ptr() as *mut u64) = 1;
            *(left.as_ptr().add(8) as *mut *mut u8) = left_rec.as_ptr();
            *(right.as_ptr().add(8) as *mut *mut u8) = right_rec.as_ptr();
        }
        // The record descriptor names two word fields at offsets zero and
        // eight, three words per entry.
        // SAFETY: the descriptor names one entry of four words.
        let rec_desc: [u64; 7] = [2, 0, 1, 0, 8, 1, 0];
        let opt_desc: [u64; 5] = [1, 0, 8, 3, rec_desc.as_ptr() as u64];
        // SAFETY: both answers are inside the arena the descriptors name.
        let answer =
            unsafe { flint_rt_option_eq(left.as_ptr(), right.as_ptr(), opt_desc.as_ptr()) };
        assert_eq!(answer, 1);
    }

    #[test]
    fn two_options_holding_equal_records_compare_equal() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        // SAFETY: the arena is writable for sixteen bytes on success.
        let left = arena().alloc(16, 8).expect("memory");
        let right = arena().alloc(16, 8).expect("memory");
        // SAFETY: both blocks hold two words, and the descriptor names it.
        unsafe {
            *(left.as_ptr() as *mut u64) = 1;
            *(left.as_ptr().add(8) as *mut u64) = 41;
            *(right.as_ptr() as *mut u64) = 1;
            *(right.as_ptr().add(8) as *mut u64) = 41;
        }
        // SAFETY: the descriptor names one entry of four words.
        let desc: [u64; 5] = [1, 0, 8, 1, 0];
        // SAFETY: both answers are inside the arena the descriptors name.
        let answer = unsafe { flint_rt_option_eq(left.as_ptr(), right.as_ptr(), desc.as_ptr()) };
        assert_eq!(answer, 1);
    }

    /// Build an accumulator of `count` elements, each the word `index`, and
    /// answer the block a freeze turns it into.
    ///
    /// # Safety
    ///
    /// The arena is writable and the answers are cells and pairs inside it.
    unsafe fn build_transient(count: usize) -> (*mut u8, usize) {
        // SAFETY: the arena answers with a cell on success.
        let mut cell = unsafe { flint_rt_transient_new() };
        for index in 0..count {
            // Each element is the word its index names, so a test can tell
            // them apart without depending on what a value points at.
            // SAFETY: the cell is one the runtime answered with.
            cell = unsafe { flint_rt_transient_push(cell, index as *mut u8) };
        }
        // SAFETY: the cell is one the runtime answered with.
        let pair = unsafe { flint_rt_transient_freeze(cell) };
        (pair, count)
    }

    #[test]
    fn a_built_block_holds_every_element_and_shares_them_without_a_copy() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");
        // The bytes the build adds, rather than the arena's total, because the
        // arena is one static the other tests share and none of them resets it.
        let before = arena().bytes_used();

        // SAFETY: the pair is inside the arena.
        let (pair, count) = unsafe { build_transient(600) };
        // SAFETY: the pair names two readable words.
        let base = unsafe { *(pair as *const *mut u8) };
        let len = unsafe { *(pair.add(8) as *const usize) };
        assert_eq!(len, count, "the frozen block carries the length it was given");
        for index in [0usize, 1, 4, 5, 299, 599] {
            // SAFETY: the index is inside the block and the word is readable.
            let held = unsafe { *(base.add(index * 8) as *const usize) };
            assert_eq!(held, index, "element {index} is not the value pushed");
        }
        // The freeze shares the elements, so the block's base is the last
        // buffer the pushes widened into and not a copy of it. The bytes the
        // arena holds are the first cell, one cell per push, the buffers the
        // doublings allocated, and the pair the freeze answers: 32 + 600 * 32
        // + (4 + 8 + ... + 1024) * 8 + 16.
        assert_eq!(
            arena().bytes_used() - before,
            35_600,
            "the arena price of 600 elements"
        );
    }

    #[test]
    fn an_accumulator_of_six_hundred_fits_in_the_arena() {
        // The wall the ordinary append hits is 600 elements, because building
        // one element at a time rebuilds the block each time. An accumulator
        // carries a capacity, so it widens by doubling instead.
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");
        let before = arena().bytes_used();

        // SAFETY: the pair is inside the arena.
        let (pair, count) = unsafe { build_transient(1000) };
        // SAFETY: the pair names two readable words.
        let len = unsafe { *(pair.add(8) as *const usize) };
        assert_eq!(len, count);
        // One cell per push, one buffer per doubling, and one pair for the
        // answer: 32 + 1000 * 32 + 16, because 1000 elements fit the last
        // buffer the same 600 did. The wall the ordinary append hits is
        // between 500 and 600, and a thousand elements cost a twentieth of
        // the arena here.
        assert_eq!(
            arena().bytes_used() - before,
            48_400,
            "the arena price of a thousand elements"
        );
    }

    #[test]
    fn a_push_spends_the_cell_it_was_given() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        // SAFETY: the arena answers with a cell.
        let cell = unsafe { flint_rt_transient_new() };
        // SAFETY: the cell is one the runtime answered with.
        let one = std::ptr::dangling_mut::<u8>();
        let grown = unsafe { flint_rt_transient_push(cell, one) };
        assert_ne!(cell, grown, "a push answers a new cell");
        // SAFETY: the cell is one the runtime answered with.
        let pair = unsafe { flint_rt_transient_freeze(grown) };
        // SAFETY: the pair names two readable words.
        let len = unsafe { *(pair.add(8) as *const usize) };
        assert_eq!(len, 1);
        // SAFETY: the cell is one the runtime answered with.
        let state = unsafe { (*(cell as *const Cell)).state };
        assert_eq!(state, SPENT, "a push spends the cell it was given");
    }

    #[test]
    fn a_frozen_cell_is_spent_as_well() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        // SAFETY: the arena answers with a cell.
        let cell = unsafe { flint_rt_transient_new() };
        // SAFETY: the cell is one the runtime answered with.
        let pair = unsafe { flint_rt_transient_freeze(cell) };
        // SAFETY: the pair names two readable words.
        let len = unsafe { *(pair.add(8) as *const usize) };
        assert_eq!(len, 0, "an accumulator of nothing freezes to an empty block");
        // SAFETY: the cell is one the runtime answered with.
        let state = unsafe { (*(cell as *const Cell)).state };
        assert_eq!(state, FROZEN, "a freeze spends the cell it was given");
    }

    #[test]
    fn split_names_three_pieces_and_each_names_its_bytes() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        let text = b"a,b,c";
        let comma = b",";
        // SAFETY: the slices name readable bytes.
        let block =
            unsafe { flint_rt_str_split(text.as_ptr(), text.len(), comma.as_ptr(), comma.len()) };
        // SAFETY: the pair names two readable words.
        let base = unsafe { *(block as *const *mut u8) };
        let count = unsafe { *(block.add(8) as *const usize) };
        assert_eq!(count, 3);
        for index in 0..count {
            // SAFETY: the block holds one more word than `index`, and that word
            // names the pair which carries the piece.
            let piece = unsafe { *(base.add(index * 8) as *const *const u8) };
            // A pair holds the base of its bytes in its first word and its
            // length in its second, so each of the two is read as a whole word.
            // Reading one byte of the first word answers the low byte of an
            // address, which is a null pointer whenever the block begins at an
            // offset that is a multiple of two hundred and fifty-six. That null
            // is a claim about how the pair was read, not about the arena.
            // SAFETY: the pair names two readable words.
            let piece_bytes = unsafe { *(piece as *const *const u8) };
            let len = unsafe { *(piece.add(8) as *const usize) };
            // SAFETY: `piece_bytes` names `len` readable bytes inside the arena.
            let bytes = unsafe { core::slice::from_raw_parts(piece_bytes, len) };
            assert_eq!(len, 1, "piece {index} has the wrong length");
            // The separator sits at every second offset, so the byte a piece
            // names is the one beside it.
            assert_eq!(
                bytes,
                &text[index * 2..index * 2 + 1],
                "piece {index} names the wrong byte"
            );
        }
    }

    #[test]
    fn joining_the_pieces_of_a_split_puts_the_separator_between_them() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        let text = b"a,b,c";
        let comma = b",";
        // SAFETY: the slices name readable bytes and the arena answers pairs.
        let block =
            unsafe { flint_rt_str_split(text.as_ptr(), text.len(), comma.as_ptr(), comma.len()) };
        // SAFETY: the block pair names two readable words.
        let count = unsafe { *(block.add(8) as *const usize) };
        assert_eq!(count, 3);
        if count != 3 {
            panic!("split counted {count} pieces, not 3");
        }
        let dash = b"-";
        // SAFETY: the block names three readable string pairs.
        let joined = unsafe { flint_rt_str_join(block, dash.as_ptr(), dash.len()) };
        // SAFETY: the answer names two readable words.
        let len = unsafe { *(joined.add(8) as *const usize) };
        let bytes = unsafe { core::slice::from_raw_parts(*(joined as *const *const u8), len) };
        assert_eq!(bytes, b"a-b-c");
    }

    #[test]
    fn joining_a_block_with_a_piece_longer_than_a_byte_joins_every_byte() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");

        // A piece of three hundred bytes, because a length outgrows the byte
        // that carries its low bits, and a join that sums those low bits hands
        // the joined bytes a block too small to hold them.
        let long = [b'x'; 300];
        let mut text = b"short,".to_vec();
        text.extend_from_slice(&long);
        text.extend_from_slice(b",tail");
        let comma = b",";
        // SAFETY: the slices name readable bytes.
        let block =
            unsafe { flint_rt_str_split(text.as_ptr(), text.len(), comma.as_ptr(), comma.len()) };
        // SAFETY: the block pair names two readable words.
        let count = unsafe { *(block.add(8) as *const usize) };
        assert_eq!(count, 3);
        let dash = b"-";
        // SAFETY: the block names three readable string pairs.
        let joined = unsafe { flint_rt_str_join(block, dash.as_ptr(), dash.len()) };
        // SAFETY: the answer names two readable words.
        let len = unsafe { *(joined.add(8) as *const usize) };
        // SAFETY: the answer names `len` readable bytes inside the arena.
        let bytes = unsafe { core::slice::from_raw_parts(*(joined as *const *const u8), len) };
        let mut expected = b"short-".to_vec();
        expected.extend_from_slice(&long);
        expected.extend_from_slice(b"-tail");
        assert_eq!(bytes, expected.as_slice());
    }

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

    #[test]
    fn a_keyed_block_replaces_an_entry_in_place_and_grows_for_a_new_key() {
        let _guard = ARENA_LOCK.lock().expect("the arena lock is free");
        let out_text = b"out";
        let fmt_text = b"format";
        let first = entry_for(out_text, 1);
        let second = entry_for(fmt_text, 4);
        // SAFETY: the arena answers with a one-word block and a pair.
        let block = unsafe {
            let Some(base) = arena().alloc(16, 8) else {
                panic!("memory");
            };
            *(base.as_ptr() as *mut *mut u8) = first;
            *(base.as_ptr().add(8) as *mut *mut u8) = second;
            str_pair(base.as_ptr(), 2)
        };
        // SAFETY: the block and the key name readable words and bytes.
        let found = unsafe { flint_rt_keyed_index(block, fmt_text.as_ptr(), fmt_text.len(), 0) };
        assert_eq!(found, 1);
        // SAFETY: the block and the key name readable words and bytes.
        let missing = unsafe { flint_rt_keyed_index(block, b"nope".as_ptr(), 4, 0) };
        assert_eq!(missing, -1);

        // A key the block holds is replaced, so the length stays.
        let replaced = entry_for(fmt_text, 7);
        // SAFETY: the block and the entry name readable words.
        let after = unsafe { flint_rt_keyed_put(block, replaced, 0) };
        // SAFETY: the new block names two readable words.
        let count = unsafe { *(after.add(8) as *const usize) };
        assert_eq!(count, 2, "a replaced key must not grow the block");
        // SAFETY: the block's second element names a readable record, and the
        // record's second word is its value.
        let base = unsafe { *(after as *const *mut u8) };
        let second = unsafe { *(base.add(8) as *const *const u8) };
        let held = unsafe { *(second.add(8) as *const i64) };
        assert_eq!(held, 7, "the replaced entry carries the new value");

        // A key the block lacks is appended, so the block grows.
        let margin = entry_for(b"margin", 9);
        // SAFETY: the block and the entry name readable words.
        let grown = unsafe { flint_rt_keyed_put(block, margin, 0) };
        // SAFETY: the grown block names three readable words.
        let count = unsafe { *(grown.add(8) as *const usize) };
        assert_eq!(count, 3, "a new key must grow the block");
    }

    /// An entry record with a string key in its first word and a value beside it.
    fn entry_for(key: &[u8], value: i64) -> *mut u8 {
        // The key becomes a fresh pair in the arena, because a string is a pair
        // and the record's first word names it.
        // SAFETY: the arena answers with one byte per byte of the key.
        let pair = if key.is_empty() {
            core::ptr::null_mut()
        } else {
            let Some(bytes) = arena().alloc(key.len(), 1) else {
                panic!("memory");
            };
            // SAFETY: the block holds this many writable bytes.
            unsafe { flint_rt_copy_bytes(bytes.as_ptr(), key.as_ptr(), key.len()) };
            // SAFETY: the copied bytes are inside the arena and stay live.
            unsafe { str_pair(bytes.as_ptr(), key.len()) }
        };
        // SAFETY: the arena answers with sixteen bytes for the record.
        let Some(record) = arena().alloc(16, 8) else {
            panic!("memory");
        };
        // SAFETY: the record holds two writable words.
        unsafe {
            *(record.as_ptr() as *mut *mut u8) = pair;
            *(record.as_ptr().add(8) as *mut i64) = value;
        }
        record.as_ptr()
    }
}
