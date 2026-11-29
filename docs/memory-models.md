# Memory models, visualized and measured

Every number below comes from running `examples/memdemo.c` on this machine with
`gcc -fsanitize=address,undefined -g -O0`. Build and run it with:

```
gcc -fsanitize=address,undefined -g -O0 examples/memdemo.c -o /tmp/memdemo
/tmp/memdemo all
```

## Stack and heap

```
high addresses
┌──────────────────────┐
│  heap                │  malloc, grows up
│  ┌────┐  ┌────┐      │  0x7b9990de0010
│  │ 16 │  │ 16 │      │
│  └────┘  └────┘      │
├──────────────────────┤
│                      │
│  free space          │
│                      │
├──────────────────────┤
│  stack               │  locals, grows down
│  ┌────┐              │  0x7b798f8f0020
│  │ 42 │              │
│  └────┘              │
└──────────────────────┘
low addresses
```

Two separate regions. The stack is freed by returning from a function. The heap is
freed by the programmer. Nothing links them, so nothing tracks who owns a heap block.

## Manual ownership

```
main ──malloc──▶ block
  │
  └──free──▶ block ──▶ back to the allocator
```

The programmer pairs every allocation with a free. If they miss one, memory leaks.
If they free twice, the allocator corrupts. If they free and keep using the pointer,
they read freed memory. Three bugs, one mechanism, and the compiler cannot help.

This is C, and it is what TypeScript compiles down to when you target Node.

## Arena

```
arena base
┌────────┬────────┬────────┐
│ block x│ block y│ block z│   bump pointer moves right
└────────┴────────┴────────┘
^                              used = 336 bytes

arena_reset()  →  used = 0, one step frees everything
                →  next block lands at 0x...0100, the same address as old x
```

Measured output:

```
arena base      0x7d8990de0100
block x         0x7d8990de0100
block y         0x7d8990de0170  (+112 bytes, contiguous)
block z         0x7d8990de01e0  (+112 bytes, contiguous)
used so far     336 bytes
  arena_reset: releasing 336 bytes in one step
after reset, new block 0x7d8990de0100  (same address as old x: yes)
```

Allocation is a pointer increment. Freeing is not a per-object operation. There is no
`free(x)`. A value lives until its arena is dropped. The cost is that the whole arena
stays alive until the last value in it is dead, so memory use follows the longest
lifetime in the region rather than the average.

C3 makes this the default in its standard library. The Zig documentation makes the
same point about Zig's design in general.

## Reference counting

```
┌────────┐         ┌────────┐
│   a    │────────▶│   b    │
│ refs=1 │         │ refs=2 │   b is owned by the program and by a
└────────┘         └────────┘

drop a  →  a.refs = 0  →  a freed  →  a's edge to b is dropped  →  b.refs = 1
drop b  →  b.refs = 0  →  b freed
```

Measured output:

```
  alloc node value=1 refs=1
  alloc node value=2 refs=1
a->next=b, so b has 2 refs (owner + a)
  release node value=1 refs=0
  free node value=1  (last reference gone)
  a's outgoing edge to node value=2 is dropped too
  release node value=2 refs=1
a is gone, b still alive with 1 refs
  release node value=2 refs=0
  free node value=2  (last reference gone)
b freed cleanly, no leak, no GC pause
```

The hard case is a cycle:

```
┌────────┐         ┌────────┐
│   c    │────────▶│   d    │
│ refs=1 │◀────────│ refs=1 │
└────────┘         └────────┘
```

After both external references are dropped, each node still has one reference, from
the other. Neither count reaches zero. The collector cannot see that nobody outside
the cycle wants the data. Measured:

```
external refs dropped. Both nodes still claim 1 refs each
nobody can reach 0 refs, so neither is freed. This is the leak.
  (32 bytes that never come back)
```

AddressSanitizer confirms it at process exit:

```
SUMMARY: AddressSanitizer: 32 byte(s) leaked in 2 allocation(s).
```

## Tracing collector

```
        root
         │
     ┌───┴────┐
     ▼         ▼
  child   grandchild        garbage (unreachable)

mark phase:   follow every edge from the root, set a mark bit
sweep phase:  free every unmarked object
```

Measured output:

```
heap has 4 objects, root holds 2 of them
  mark obj 0 (value=10)
  mark obj 1 (value=11)
  mark obj 2 (value=12)
  free  obj 3 (value=99)  unreachable from root
```

The collector finds the garbage and handles cycles, because it traces reachability
instead of counting references. The cost is a runtime, a root set, a mark bit per
object, and a pause or an incremental phase whenever the heap grows.

A collector is also the hardest thing to run freestanding. It needs to know the size
and layout of every object, which means the runtime must control every allocation. The
C3 blog post above makes the same argument in reverse, by dropping the collector
entirely.

## Linear ownership

```
fn take(s: String) -> u32 { s.len() }   // s is moved here

let s = String::from("hi");
let n = take(s);
println!("{}", s);   // ERROR: s was moved
```

The compiler rejects the program, so there is no use-after-free to debug at runtime.
The cost lands on the programmer and on the checker. The checker must reason about
aliases, moves, and lifetimes, which is the hardest part of a type system to get
right.

## Comparison

| Model | Who frees | When | Cost | Failure mode |
|---|---|---|---|---|
| Manual | Programmer | Whenever they call free | None | Leaks, double free, use after free |
| Arena | Arena owner | When the arena is dropped | One pointer bump | Memory held longer than needed |
| Reference counting | Runtime | When the count hits zero | One counter per object | Cycles leak |
| Tracing collector | Runtime | When a collection cycle runs | Runtime, mark bits, pauses | Stop-the-world latency |
| Linear ownership | Compiler | Compile time, by rejecting the program | Checker complexity, ownership rules | Programmer friction |

## The decision follows from value semantics

If every value in the language is immutable, and there is no way to create a mutable
reference to a mutable object, then cycles cannot exist. Without cycles, reference
counting has nothing to leak. Without reference counting, a tracing collector has
nothing to justify its runtime.

What remains is the arena. Allocation is a pointer bump, freeing is dropping the
arena, and the runtime is a few hundred bytes of bump allocator plus the device
drivers. That is a runtime a freestanding kernel can carry.

This is why the language design has to come first. The memory model is a consequence
of the value semantics, not a separate choice.
