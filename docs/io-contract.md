# Guest I/O contract

This document is reference. It states what the guest image writes, where the
loader reads it, and what each side may assume. Stage 3 builds the guest side.
Stage 5 builds the loader.

## Serial output

The guest writes bytes to the 8250 UART at COM1, base address `0x3f8`.

| Register | Offset | Use |
|---|---|---|
| THR | `0x3f8` | Transmit holding register. The guest writes one byte. |
| LSR | `0x3fd` | Bit 5 signals the transmit register is empty. The guest waits on it. |

The guest initialises the port once. It sets the divisor latch to 1 for 115200
baud, 8 data bits, no parity, one stop bit, and enables the FIFO. The loader
reads bytes from the port while the guest runs.

Output is the only channel. The guest has no input, no file system, and no
network. There is no `stdout` on a machine with no operating system, so the
serial port is not a convenience. It is the interface.

## Exit status

The guest stops by writing a byte to port `0x501`. The byte is the exit status
as an unsigned value.

The loader traps that port write and stops the guest. The status byte is the
program's result. A guest that never writes to `0x501` never finishes, so a
guest that hangs is indistinguishable from a guest that computes forever.

## Memory

The guest runs in one arena, 1 MiB by default, over static memory. There is no
heap allocator and no second arena. A value lives until the arena resets, and
nothing resets it while the program runs.

The stack is a fixed static region, separate from the arena. The entry point
sets the stack pointer before it calls `flint_main`.

## Entry point

| Symbol | Meaning |
|---|---|
| `_start` | Sets the stack, calls `flint_main`, then exits with its status. |
| `flint_main` | Returns an `i32` status. Stage 4 emits the call to this symbol. |

## What the loader owns

The loader decides which port writes mean exit and which mean output. Nothing in
the guest decides. That split keeps the guest free of any decision about who is
watching.
