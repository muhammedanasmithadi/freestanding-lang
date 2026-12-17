//! Arena checks. They run on the host over a page aligned base, which is the
//! base the guest arena gives its memory too.

use std::sync::Mutex;

use core::ptr::NonNull;

use flint_rt::arena::{Arena, GUEST_ARENA_ALIGN, GUEST_ARENA_BYTES};
use flint_rt::bridge::flint_rt_record_eq;

/// Bytes each test arena owns. A multiple of the page size.
const TEST_CAP: usize = 8192;

/// Bytes the test arena rents, so it can round its base up to a page.
const TEST_RENT: usize = TEST_CAP + GUEST_ARENA_ALIGN;

/// The runtime is single threaded, so two tests that reach for the guest arena
/// must not run at once. This lock stands in for the runtime's one thread.
static GUEST_ARENA_LOCK: Mutex<()> = Mutex::new(());

/// An arena over memory that outlives it, so a returned pointer stays valid.
///
/// The base is page aligned because a block is aligned to `align` only when the
/// base is aligned to `align` too.
fn arena(cap: usize) -> Arena {
    assert!(cap <= TEST_CAP, "the test arena holds {TEST_CAP} bytes");
    let memory: &'static mut [u8; TEST_RENT] = Box::leak(Box::new([0; TEST_RENT]));
    let base = (memory.as_ptr() as usize + GUEST_ARENA_ALIGN - 1) & !(GUEST_ARENA_ALIGN - 1);
    Arena::new(base, cap)
}

fn addr(block: NonNull<u8>) -> usize {
    block.as_ptr() as usize
}

#[test]
fn a_block_with_align_16_starts_on_a_16_byte_boundary() {
    let mut a = arena(TEST_CAP);
    let block = a.alloc(1, 16).expect("one byte fits");
    assert_eq!(addr(block) % 16, 0);
}

#[test]
fn two_blocks_do_not_overlap_and_touch() {
    let mut a = arena(TEST_CAP);
    // Both sizes are multiples of 16, so no padding sits between the blocks.
    let first = a.alloc(16, 16).expect("16 bytes fit");
    let second = a.alloc(32, 16).expect("32 bytes fit");
    assert_eq!(addr(second) - addr(first), 16);
    assert_eq!(a.bytes_used(), 48);
}

#[test]
fn a_block_between_two_others_does_not_overlap_either() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc(16, 16).expect("16 bytes fit");
    let second = a.alloc(16, 16).expect("16 bytes fit again");
    let third = a.alloc(16, 16).expect("16 bytes fit a third time");
    assert_eq!(addr(second) - addr(first), 16);
    assert_eq!(addr(third) - addr(second), 16);
    assert_eq!(a.bytes_used(), 48);
}

#[test]
fn an_over_aligned_block_starts_on_the_boundary() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc(24, 16).expect("24 bytes fit");
    let block = a.alloc(8, 64).expect("8 bytes fit at 64");
    assert_eq!(addr(block) % 64, 0);
    // The offset moves from 24 to 64, so 40 bytes of padding sit between the
    // block and the offset the cursor had reached.
    assert_eq!(addr(block) - addr(first), 64);
    assert_eq!(a.bytes_used(), 72);
}

#[test]
fn over_alignment_past_64_also_lands() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc(24, 16).expect("24 bytes fit");
    let block = a.alloc(16, 512).expect("16 bytes fit at 512");
    assert_eq!(addr(block) % 512, 0);
    // The offset moves from 24 to 512.
    assert_eq!(addr(block) - addr(first), 512);
    assert_eq!(a.bytes_used(), 528);
}

#[test]
fn over_alignment_up_to_the_page_lands() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc(24, 16).expect("24 bytes fit");
    // The offset moves from 24 to 4096.
    let block = a
        .alloc(16, GUEST_ARENA_ALIGN)
        .expect("16 bytes fit at a page");
    assert_eq!(addr(block) % GUEST_ARENA_ALIGN, 0);
    assert_eq!(addr(block) - addr(first), GUEST_ARENA_ALIGN);
    assert_eq!(a.bytes_used(), GUEST_ARENA_ALIGN + 16);
}

#[test]
fn alloc_zeroed_zeroes_memory_that_is_already_dirty() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc_zeroed(32, 16).expect("32 bytes fit");
    // SAFETY: the block is 32 writable bytes inside the arena this test owns.
    unsafe {
        core::ptr::write_bytes(first.as_ptr(), 0xff, 32);
    }
    a.reset();
    let second = a.alloc_zeroed(32, 16).expect("32 bytes fit again");
    assert_eq!(addr(second), addr(first));
    // SAFETY: the block is 32 readable bytes inside the arena this test owns.
    let bytes = unsafe { core::slice::from_raw_parts(second.as_ptr(), 32) };
    assert_eq!(bytes, &[0u8; 32]);
}

#[test]
fn alloc_zeroed_hands_out_a_block_that_reads_as_nothing_but_zeroes() {
    let mut a = arena(TEST_CAP);
    let _before = a.alloc_zeroed(4096, 16).expect("4096 bytes fit");
    // SAFETY: the block is 4096 writable bytes inside the arena this test owns.
    unsafe {
        core::ptr::write_bytes(_before.as_ptr(), 0x5a, 4096);
    }
    a.reset();
    let after = a.alloc_zeroed(4096, 16).expect("4096 bytes fit again");
    // SAFETY: the block is 4096 readable bytes inside the arena this test owns.
    let bytes = unsafe { core::slice::from_raw_parts(after.as_ptr(), 4096) };
    assert!(bytes.iter().all(|byte| *byte == 0));
}

#[test]
fn an_over_large_request_fails_and_the_arena_stays_usable() {
    let mut a = arena(1024);
    let first = a.alloc(64, 16).expect("64 bytes fit");
    assert!(a.alloc(2048, 16).is_none());
    let second = a.alloc(64, 16).expect("64 bytes still fit");
    assert_eq!(addr(second) - addr(first), 64);
    assert_eq!(a.bytes_used(), 128);
    assert_eq!(a.high_water(), 128);
}

#[test]
fn a_request_that_fits_nowhere_returns_none_and_changes_nothing() {
    let mut a = arena(64);
    assert!(a.alloc(65, 1).is_none());
    assert_eq!((a.bytes_used(), a.bytes_free(), a.high_water()), (0, 64, 0));

    // The arena still hands out the whole span, and the two blocks touch.
    let first = a.alloc(32, 1).expect("32 bytes fit");
    let second = a.alloc(32, 1).expect("32 bytes fit again");
    assert_eq!(addr(second) - addr(first), 32);
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (64, 0, 64)
    );
}

#[test]
fn reset_returns_the_same_address_for_the_next_allocation() {
    let mut a = arena(TEST_CAP);
    let first = a.alloc(128, 16).expect("128 bytes fit");
    a.reset();
    let second = a.alloc(128, 16).expect("128 bytes fit again");
    assert_eq!(addr(second), addr(first));
}

#[test]
fn the_counters_tell_the_truth_after_a_sequence() {
    let mut a = arena(1024);
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (0, 1024, 0)
    );

    let _one = a.alloc(16, 16).expect("16 bytes fit");
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (16, 1008, 16)
    );

    let _two = a.alloc(16, 16).expect("16 bytes fit again");
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (32, 992, 32)
    );

    // The offset moves from 32 to 64 for a 64 byte alignment.
    let _three = a.alloc(8, 64).expect("8 bytes fit at 64");
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (72, 952, 72)
    );

    // A failed request moves neither the cursor nor the peak.
    assert!(a.alloc(4096, 16).is_none());
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (72, 952, 72)
    );

    a.reset();
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (0, 1024, 0)
    );

    let _four = a.alloc(8, 16).expect("8 bytes fit");
    assert_eq!(
        (a.bytes_used(), a.bytes_free(), a.high_water()),
        (8, 1016, 8)
    );
}

#[test]
fn the_guest_arena_survives_reset_and_use_from_two_calls() {
    let _guard = GUEST_ARENA_LOCK.lock().expect("the lock is never poisoned");
    let first = {
        let guest = flint_rt::arena::arena();
        guest.reset();
        addr(
            guest
                .alloc(32, 16)
                .expect("32 bytes fit in the guest arena"),
        )
    };

    let second = {
        let guest = flint_rt::arena::arena();
        assert_eq!(
            guest.bytes_used(),
            32,
            "the first call's block is still in use"
        );
        guest.reset();
        addr(
            guest
                .alloc(32, 16)
                .expect("32 bytes fit in the guest arena"),
        )
    };

    assert_eq!(first, second);
}

#[test]
fn the_guest_arena_has_the_declared_size() {
    let _guard = GUEST_ARENA_LOCK.lock().expect("the lock is never poisoned");
    let guest = flint_rt::arena::arena();
    guest.reset();
    assert_eq!(guest.bytes_free(), GUEST_ARENA_BYTES);
    assert!(guest.alloc(GUEST_ARENA_BYTES, 1).is_some());
    assert!(guest.alloc(1, 1).is_none());
    guest.reset();
}

#[test]
fn the_guest_arena_covers_twice_the_measured_corpus_peak() {
    // examples/ported/extract.fl peaked at 1,029,528 bytes under the one MiB
    // arena on 2026-12-17 — 98.2% of it, leaving nineteen kilobytes. The arena
    // doubled that day. This pins the floor so the headroom cannot silently
    // regress below twice the peak the corpus was measured at.
    const CORPUS_PEAK: usize = 1_029_528;
    assert!(
        GUEST_ARENA_BYTES >= 2 * CORPUS_PEAK,
        "the guest arena must hold at least twice the measured corpus peak, holds {GUEST_ARENA_BYTES}"
    );
}

#[test]
fn the_guest_arena_honors_a_page_aligned_request() {
    let _guard = GUEST_ARENA_LOCK.lock().expect("the lock is never poisoned");
    let guest = flint_rt::arena::arena();
    guest.reset();
    let block = guest
        .alloc(GUEST_ARENA_ALIGN, GUEST_ARENA_ALIGN)
        .expect("a page fits at a page alignment");
    assert_eq!(addr(block) % GUEST_ARENA_ALIGN, 0);
    assert_eq!(guest.bytes_used(), GUEST_ARENA_ALIGN);
    guest.reset();
}

/// A descriptor the emitter would write: one string field at offset zero.
#[test]
fn a_record_comparison_walks_a_descriptor() {
    let pair: [u64; 2] = [b"Ana".as_ptr() as u64, 3];
    let nested_pair: [u64; 2] = [b"Ana".as_ptr() as u64, 3];
    let other_pair: [u64; 2] = [b"Bob".as_ptr() as u64, 3];

    // One entry of three words: offset zero, kind two, no nested descriptor.
    let descriptor: [u64; 4] = [1, 0, 2, 0];

    // Each field holds two words: the pointer to the bytes, then the length.
    let left = [pair.as_ptr() as u64, 0];
    let right = [nested_pair.as_ptr() as u64, 0];
    let different = [other_pair.as_ptr() as u64, 0];

    unsafe {
        let a = flint_rt_record_eq(
            left.as_ptr().cast(),
            right.as_ptr().cast(),
            descriptor.as_ptr(),
        );
        assert_eq!(a, 1, "equal strings in equal records must compare equal");
        let b = flint_rt_record_eq(
            left.as_ptr().cast(),
            different.as_ptr().cast(),
            descriptor.as_ptr(),
        );
        assert_eq!(b, 0, "different strings must compare unequal");
        let c = flint_rt_record_eq(
            left.as_ptr().cast(),
            right.as_ptr().cast(),
            descriptor.as_ptr(),
        );
        assert_eq!(c, 1);
    }
}
