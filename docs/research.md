# Research notes

Everything below was fetched directly from primary sources on 2026-11-26. The web
search integration returned HTTP 402 for every query, so no search results were used.
Any claim marked "not verified" was not confirmed by a fetch.

## What "bare metal" can mean

| Target | What runs it | What you must supply | Status |
|---|---|---|---|
| JS on Node or a browser | A JavaScript engine | Nothing new | JavaScript quirks survive in the language |
| Native executable | Machine code with an OS present | Code generator, allocator, I/O | Reachable, but still hosted |
| WebAssembly | A Wasm host such as Wasmtime | Wasm backend plus host | No JS engine if the host is not Node |
| Interpreter in C, Rust, or Zig | Your own VM | Parser, bytecode, dispatch loop | Easiest backend, slower code |
| Freestanding | Your code is the environment | Boot entry, allocator, drivers, no libc | The target we chose |

Freestanding on a PC means a bootloader hands control to our ELF. On a microcontroller
our program is the firmware. The Zig documentation describes the same distinction:
`zig build-exe math.zig -target wasm32-freestanding -fno-entry --export=add`.

## Local projects

A scan of all 71 directories under `/home/anas/Projects` found no compiler, VM, linker,
or freestanding toolchain to fork.

- `/home/anas/Projects/Aurora` is the only language implementation. It is a native
  C11 interpreter for a document language, about 6,675 lines across 25 first-party
  files, hosted on X11 with libc. It has no license file. It proves a point we already
  knew: a small tree-walking interpreter in C is a few thousand lines.
- `/home/anas/Projects/c-and-machines` is a C and systems course. A compiler and an
  emulator appear there as future work, not as code.
- `/home/anas/Projects/elm-lang-test` is an Elm 0.19.2 application. Elm compiles to
  JavaScript.
- `/home/anas/Projects/acer-fan` and `/home/anas/Projects/acer-rgb` are Linux kernel
  modules. They show how to touch hardware from kernel code, which is the reference
  material for our device layer.

Conclusion: the base project comes from the open-source landscape.

## Candidate compiler bases

### chibicc

Fetched from `https://raw.githubusercontent.com/rui314/chibicc/main/README.md`.

A small C11 compiler, about 10,000 lines of C, written for a book. Four stages:
tokenize, preprocess, parse, codegen. It emits x86-64 assembly directly, has no
optimizer, and allocates everything with `calloc` and never frees, on the stated
reasoning that compilers are short-lived.

Strengths: readable code, one feature per commit, compiles Git, SQLite, and itself.
Weakness: it targets Linux with libc, and it implements C, not our language.

Use: the reference for what a small native compiler looks like, and a source of
patterns for the code generator.

### Roc

Fetched from `https://roc-lang.org/` and
`https://raw.githubusercontent.com/roc-lang/roc/main/docs/langref/platforms.md`.

Roc has no null and no exceptions. Its type system is sound. The compiler is written
in Zig and emits machine code through LLVM. Its architecture is built for our goal:
"Every Roc application is built on exactly one platform, and that platform (not Roc's
standard library) provides all of the application's I/O primitives."

A Roc platform is a Zig package that supplies I/O. The documentation even shows a
platform for robots and a clock driving LCD panels. This is the freestanding story we
want, already designed.

Weaknesses: the syntax is ML-style, not TypeScript-like. The platform concept assumes
an OS for the common platforms, so a true no-OS platform would be new work.

### Nim

Fetched from `https://nim-lang.org/docs/manual.html` and
`https://nim-lang.org/docs/nimc.html`, version 2.4.2.

Nim has sum types, object variants, and pattern matching. The compiler has real
embedded support: `nim c --os:any --mm:arc -d:useMalloc`, plus
`--mm:arc|orc|refc|markAndSweep|boehm|go|none|regions`. The default allocator is TLSF,
designed for embedded devices. Nim compiles through a C backend, so `-nostdlib` and
custom linker scripts are reachable. License is MIT.

Weaknesses: exceptions, `nil`, `cast`, and `uncheckedAccess` are all in the language,
and removing them is a large change. Syntax is Python-like.

### C3

Fetched from `https://c3-lang.org/`, `https://c3-lang.org/language-common/memory/`, and
the blog post "How C3 Manages Memory Without Leaks, GC, or Borrow Checkers", version
0.8.6.

C3 is C-like with optionals, explicit error handling, contracts, and `defer`. Its
default allocator is a temporary region allocator, which is an arena. Its compiler
`c3c` is written in C.

Weaknesses: C3 has `any` interfaces, which is an escape hatch of the kind we are
removing. Freestanding support was not verified from the fetched pages.

### V

Fetched from `https://docs.vlang.io/` and `https://docs.vlang.io/cross-compilation.html`.

V compiles through a C backend and can emit portable C with `-os cross`. The fetched
cross-compilation page lists Windows, Linux, and FreeBSD only. No bare-metal claim was
found in the fetched pages.

### TypeScript

`typescript-go` is Microsoft's Go port of the compiler. It gives us a production type
checker to study, and TypeScript-like syntax. It cannot give us a freestanding
runtime, and its semantics are JavaScript's by definition. Use it as a reference for
how a checker is built, not as a base.

### Elm

Sound semantics, no null, no exceptions. The compiler is Haskell and the official
backend is JavaScript. The semantics are worth reading. The backend is not worth
forking for this goal.

### M2-Planet

Listed for completeness as a compiler designed for building an operating system
without libc. The README fetch returned 404 on both `master` and `main`, and the
GitHub page extract came back empty. Details are not verified.

## Host language for our compiler

The compiler itself must build on this machine and ideally support freestanding
targets.

| Host | Installed | Why |
|---|---|---|
| C | gcc 16.2.1, clang 22.1.8 | No dependencies, links anywhere, the language chibicc uses |
| Rust | rustc and cargo present | Memory safety in the compiler, good crates, `x86_64-unknown-none` target exists upstream |
| Zig | installable through mise, 0.17.1 available | No runtime by design, arena allocators in the standard library, freestanding targets built in |
| Go | 1.27.0 present | Easy compiler work, but a GC and a runtime in the host |

The Zig documentation states the case for Zig as a host language plainly: "The Zig
language performs no memory management on behalf of the programmer. This is why Zig
has no runtime, and why Zig code works seamlessly in so many environments, including
real-time software, operating system kernels, embedded devices, and low latency
servers."

## This machine

| Fact | Value | How it was checked |
|---|---|---|
| Compilers | gcc 16.2.1, clang 22.1.8 | `gcc --version`, `clang --version` |
| Rust | rustc and cargo present | `command -v` |
| Go | 1.27.0 | `command -v` |
| Assembler and linker | nasm, ld present | `command -v` |
| Zig | absent, installable via mise at 0.17.1 | `mise ls-remote zig` |
| QEMU | absent. The dnf metadata load fails with "repomd.xml GPG signature verification error" | `dnf list --available qemu-system-x86_64` |
| KVM | `/dev/kvm` present, 32 logical CPUs report vmx or svm | `ls -l /dev/kvm`, `grep -c -E 'vmx\|svm' /proc/cpuinfo` |
| Rust bare-metal target | `x86_64-unknown-none` not installed yet | `rustup target list --installed` |

KVM changes the test plan. We do not need QEMU. A small loader can place our
freestanding ELF in guest memory, enter long mode, and read the guest serial port.
That loader is a few hundred lines, and `/dev/kvm` is already open to us.

## Recommendation

Fork chibicc as the structural base for the compiler, write it in Rust or Zig, and
replace the C grammar with ours. Borrow the semantics from Roc and Elm. Build the
freestanding platform layer the way Roc models platforms, as a separate package that
supplies I/O.

The reason to modify an existing compiler rather than start from nothing is the code
generator. Hand-written x86-64 assembly generation is the least interesting and most
error-prone part of the work, and chibicc already solves it.

The reason not to fork Roc or Nim is that both encode a language we do not want.
Removing null, exceptions, and casts from Nim is a redesign with a large diff.
Reading their designs and writing our own smaller front end is cheaper.
