//! A bump allocator over a fixed region of memory.
//!
//! Flint values are immutable, so no reference cycle can exist. Without cycles
//! an arena needs no collector and no per-object free. Allocation is a pointer
//! bump and freeing is a reset. See `docs/memory-models.md` for the measurement
//! that picked this model.

use core::ptr::NonNull;

/// A bump allocator over bytes `start` through `start + cap`.
///
/// `offset` and `peak` count bytes from `start`, so `bytes_used` is `offset` and
/// a block's address is `start + offset`. `offset` is the only cursor that moves
/// during a call, which is why a failed allocation can leave the arena untouched.
///
/// A block is aligned to `align` only when `start` is aligned to `align`. The
/// caller supplies the base, so the caller owns that promise. See
/// [`GUEST_ARENA_ALIGN`].
pub struct Arena {
    start: usize,
    end: usize,
    offset: usize,
    peak: usize,
}

impl Arena {
    /// Create an arena over `cap` bytes that begin at `start`.
    pub const fn new(start: usize, cap: usize) -> Self {
        // Saturate instead of wrapping, so a nonsense capacity never produces an
        // end below the start.
        let end = if usize::MAX - start < cap {
            usize::MAX
        } else {
            start + cap
        };
        Self {
            start,
            end,
            offset: 0,
            peak: 0,
        }
    }

    /// Take `size` bytes aligned to `align`, which is a power of two.
    ///
    /// Returns `None` when the request does not fit, and leaves every field as
    /// it was in that case.
    pub fn alloc(&mut self, size: usize, align: usize) -> Option<NonNull<u8>> {
        debug_assert!(align.is_power_of_two(), "align must be a power of two");
        // A power of two align rounds up exactly with a mask.
        let mask = align - 1;
        let begin = (self.offset.checked_add(mask)?) & !mask;
        let end = begin.checked_add(size)?;
        if end > self.end - self.start {
            return None;
        }
        self.offset = end;
        if end > self.peak {
            self.peak = end;
        }
        NonNull::new((self.start + begin) as *mut u8)
    }

    /// Take `size` zeroed bytes aligned to `align`.
    ///
    /// [`core::ptr::write_bytes`] lowers to a `memset` call, and `compiler_builtins`
    /// inside the same archive defines it. No libc stands behind the call.
    pub fn alloc_zeroed(&mut self, size: usize, align: usize) -> Option<NonNull<u8>> {
        let block = self.alloc(size, align)?;
        // SAFETY: the block holds exactly `size` writable bytes that live inside
        // the arena, and nothing has read them since the arena was constructed.
        unsafe {
            core::ptr::write_bytes(block.as_ptr(), 0, size);
        }
        Some(block)
    }

    /// Drop every allocation at once.
    ///
    /// The next allocation lands on the same address as the first allocation
    /// after construction, and the peak goes back to zero.
    pub fn reset(&mut self) {
        self.offset = 0;
        self.peak = 0;
    }

    /// Bytes handed out since construction or the last reset.
    pub fn bytes_used(&self) -> usize {
        self.offset
    }

    /// Bytes still free.
    pub fn bytes_free(&self) -> usize {
        self.end - self.start - self.offset
    }

    /// Peak bytes handed out since construction or the last reset.
    pub fn high_water(&self) -> usize {
        self.peak
    }
}

/// The alignment the guest arena's memory carries. One page, so every alignment
/// up to and including a page is honored exactly.
pub const GUEST_ARENA_ALIGN: usize = 4096;

/// Bytes in the one guest-wide arena. Two MiB covers the corpus's measured
/// working set: `examples/ported/extract.fl` peaked at 1,029,528 bytes
/// (98.2% of one MiB), so one MiB left one program with nineteen kilobytes of
/// headroom. Doubling is free: the arena is static memory inside a guest that
/// already maps guest RAM far larger than this, and no page is committed the
/// program does not write. A reset returns everything.
pub const GUEST_ARENA_BYTES: usize = 2 * 1024 * 1024;

/// Arena memory that starts on a page boundary. The array alone would carry an
/// alignment of one byte, which would break every over-aligned request.
#[repr(align(4096))]
#[allow(dead_code)]
struct ArenaMemory([u8; GUEST_ARENA_BYTES]);

static mut GUEST_ARENA_MEMORY: ArenaMemory = ArenaMemory([0; GUEST_ARENA_BYTES]);

static mut GUEST_ARENA: Arena = Arena::new(0, GUEST_ARENA_BYTES);

/// The one arena. Every Flint value the runtime hands out comes from here.
#[allow(static_mut_refs)]
pub fn arena() -> &'static mut Arena {
    // SAFETY: the runtime is single threaded and this is the only arena, so a
    // borrow starts only after the previous one is dead.
    unsafe {
        let guest = &mut *core::ptr::addr_of_mut!(GUEST_ARENA);
        // The start address is not readable at compile time, so the first call
        // binds the arena to its static memory.
        if guest.start == 0 {
            guest.start = core::ptr::addr_of_mut!(GUEST_ARENA_MEMORY) as usize;
            guest.end = guest.start + GUEST_ARENA_BYTES;
        }
        guest
    }
}
