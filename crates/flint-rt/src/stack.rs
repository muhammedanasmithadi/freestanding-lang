//! The stack floor a program may not run past.
//!
//! The guest gets a static stack array in .bss, and a program may use the part
//! of it this module names. A program that recurses past the floor does not get
//! a clean message by luck; it walks into whatever memory sits below. The
//! emitter guards every prologue against this floor, and the hosted build uses
//! the same capacity so a program that traps under `--run` is the same program
//! that traps on the machine.

use crate::bridge::TRAP_STATUS;
use crate::io::{write_str, Io, SelectedIo};

/// Bytes of stack a Flint program may use, counting every frame it opens.
///
/// The guest stack array and this capacity move together. A capacity larger
/// than the array wraps the subtraction in `flint_rt_init_stack`, the floor
/// lands above the stack, and the guard fires almost at once, which is how a
/// first attempt at raising this number made a guest trap at a depth of one
/// hundred. What the array holds past this capacity is the room the trap path
/// needs to report. The hosted build uses the same number, so `flintc --run`
/// answers the same question the guest would answer.
pub const FLINT_STACK_CAPACITY: usize = 224 * 1024;

/// Below this address a Flint frame must not go.
#[no_mangle]
static mut FLINT_STACK_FLOOR: usize = 0;

fn current_rsp() -> usize {
    let value: usize;
    // SAFETY: reading rsp is a register move with no side effect. Rust inline
    // assembly spells Intel syntax by default, so the destination comes last.
    unsafe {
        core::arch::asm!("mov {}, rsp", out(reg) value, options(nostack, nomem));
    }
    value
}

/// Put the floor `FLINT_STACK_CAPACITY` bytes below the stack the caller has.
///
/// Both entry points call this once, before any Flint frame opens, so the
/// emitter can read the floor with one load in every prologue.
#[no_mangle]
pub extern "C" fn flint_rt_init_stack() {
    // SAFETY: single threaded, and this runs once before a Flint frame exists.
    unsafe {
        FLINT_STACK_FLOOR = current_rsp() - FLINT_STACK_CAPACITY;
    }
}

/// Read the floor. Zero means no program called the init, so the guard cannot
/// fire and must not trap a program that never ran.
#[no_mangle]
pub extern "C" fn flint_rt_stack_floor() -> usize {
    // SAFETY: single threaded. The emitter only reads it.
    unsafe { FLINT_STACK_FLOOR }
}

/// The stack ran out before the program finished.
#[no_mangle]
pub extern "C" fn flint_rt_stack_overflow() -> ! {
    {
        let mut io = SelectedIo::new();
        write_str(
            &mut |byte| io.put_byte(byte),
            "flint: the stack is exhausted\n",
        );
    }
    SelectedIo::new().exit(TRAP_STATUS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_floor_sits_below_the_stack_when_a_program_starts() {
        flint_rt_init_stack();
        let floor = flint_rt_stack_floor();
        let here = current_rsp();
        // The floor is a capacity below the stack the init call had, and this
        // test asks from a shallower frame, so the gap is at least a capacity.
        assert!(floor < here, "floor {floor} is not below {here}");
        assert!(here - floor >= FLINT_STACK_CAPACITY);
    }
}
