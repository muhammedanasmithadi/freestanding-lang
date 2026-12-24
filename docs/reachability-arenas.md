# Research: Reachability types for Flint arenas

**Paper:** Siyuan He, Songlin Jia, Yuyan Bao, Tiark Rompf, *When Lifetimes Liberate: A Type System for Arenas with Higher-Order Reachability Tracking*, arXiv:2509.04253 v3 (28 Mar 2026), SPLASH 2026 / OOPSLA. Purdue + Augusta University. Formalized in the `A<:♦` and `{A}<:♦` calculi, proven type-safe and memory-safe in Rocq. Artifact: github.com/tiarkrompf/reachability.

**Flint as it stands today** (`/home/anas/Projects/freestanding-lang`):
- One global bump arena, `GUEST_ARENA` (2 MiB), in `crates/flint-rt/src/arena.rs`; `alloc` bumps, `reset` frees everything at once. `crates/flint-rt/src/bridge.rs` exposes `flint_rt_alloc` / `flint_rt_reset`.
- `crates/flint-check/src/types.rs`: `Type` enum has no region, lifetime, or reachability annotation.
- `crates/flint-check/src/checker.rs`: `Checker` with `Ctx`, `check_expr`, `check_fn`, `check_record`, `check_array`; subtyping lives in `Type::assignable` in types.rs. No capture analysis, no qualifier inference.
- `crates/flint-codegen/src/emit.rs`: emits x86-64 asm calling the runtime bridge; blocks are arena blocks laid out by field name.

This report assesses adopting the paper's reachability-type arena system for Flint.

---

## 1. The three allocation modes

The paper's surface syntax (Table 2, §3.1.1) offers exactly three ways to introduce a reference. All three produce the same reference type shape `Ref[T]^q`; the difference is entirely in the reachability qualifier `q` and the lifetime discipline.

| Mode | Syntax | Qualifier / arena | Lifetime | Can escape? |
|------|--------|-------------------|----------|-------------|
| (a) Fresh first-class | `new Ref(t)` | `Ref[T]^♦` — fresh shadow arena, non-lexical | Non-lexical | Yes — can be returned, stored, captured |
| (b) Fresh second-class | `new Ref(t) scoped` (core: `ref t as x in b`) | `Ref[T]^♦` but `x` must not occur in the scope's return type or qualifier | Lexical, stack discipline | No — `t-refin` forbids `x` in the return type/qualifier |
| (c) Coallocation via shadow arenas | `new Ref(t) at r` | `Ref[T]^r` — same shadow arena as proxy `r`, `r <: ...` chains | Same as `r` | Follows `r`; a whole arena is one reachability unit |

- **(a)** `new Ref(7)` allocates a fresh location and marks it `♦` (fresh, not yet bound to a variable). The arena contains exactly that one cell. Because the qualifier is `♦` and there is no lexical owner, the reference is first-class: it can be returned from a function, stored in a record, or captured by a closure that outlives its creator.
- **(b)** Scoped allocation binds `x` only inside the scope body. The static rule `t-refin` (§5.3.1) requires `x ∉ fv(Q)` of the scope's return type `Q`, so the scoped cell cannot escape — not directly, and not transitively through a reference that points at it (`new Ref(x)` returning is rejected unless upcast to `Top`, which forbids dereferencing). This is selective stack discipline without borrow checking.
- **(c)** `new Ref(8) at a0` places the new cell in `a0`'s shadow arena; the new reference inherits `a0`'s qualifier. Chains (`a2 at a1 at a0`) all denote the same arena at runtime. Shadow arenas are abstract — not named, not constructed — an existing reference is the proxy. A single reference cell can serve as the handle passed around when only the arena is needed (e.g., for coallocation).

Two-dimensional store (§3.2.1): every location is `(ℓ, o)`, an arena identity `ℓ` plus an intra-arena offset `o`. Reachability is tracked coarsely at arena level `ℓ`, so every cell in one arena shares one reachability identity. This is what makes coallocation and bulk reasoning possible.

---

## 2. How reachability types track individual and grouped resources uniformly

A type carries a **reachability qualifier** `q` — a statically approximated set of variables/locations the term may reach (§2.1.1).

- `Ref[T]^q`: reference to a `T`, may reach everything in `q`. Integers/booleans are untracked (no qualifier).
- Freshness `♦` marks a reference not yet bound; after binding, a variable's minimal qualifier is `{itself}`, and subtyping upcasts an alias to its recorded qualifier (§2.1.2): `val s = r` gives `s : Ref[T]^s <: Ref[T]^r`.
- Functions carry a qualifier too: `(T -> U)^q` records the free resources the closure captures (§2.1.2). `def f1() = !r` has type `(() -> Int)^r`.
- Higher-order parametricity: function abstraction quantifies over the qualifier; application substitutes qualifiers. The domain qualifier controls sharing — `♦q` requires the argument to be fresh relative to the function (separation); a concrete `q` permits controlled overlap (§2.1.3). Example: `f(x : Ref[Int]^♦{u})` may share only `u` with the caller, not `v`; `f(v)` is a type error because `{v} ∩ {u,v} ⊄ {♦u}`.
- Uniformity: individual cells and whole arenas use the same type form `Ref[T]^q`. Coallocation makes `a0`, `a1`, `a2` interchangeable identifiers for one arena (§3.1.1), so generic code written over `Ref[T]^q` works identically whether `q` names one cell or a whole shadow arena.
- Subsumption/subtyping `Q <: T^q` requires `q ⊆ φ` (the observation filter) (§5.4), so a term can only be viewed at a qualifier the current context may observe.

This is the "higher-order parametric nature" the abstract promises: regions are expressed as function abstraction over qualifiers, not as special region parameters with explicit enter/exit capabilities (contrast Reggio/Verona and Cyclone, §8).

---

## 3. Why this matters for Flint

Flint today cannot express any of these patterns, because the single global arena has no region polymorphism and no notion of a value outliving its creator:

- **Callbacks / event loops:** a callback captured in a registration closure must outlive the function that registered it (§6.2 case study: `makeHandler` coallocates handlers in non-lexical pool `rp`, returns a handler whose arena `rp` escapes `makeHandler`). Flint's single arena is never freed until the program ends, so there is no static way to say "this callback pool dies when `makeHandler` dies" — and no way to have multiple independently-lifetimed pools at all.
- **Cyclic graphs sharing one arena:** with one qualifier per cell and telescoping order (§2.2), a cell cannot transitively reach a later-allocated cell, so multi-hop cycles (doubly linked lists, fixed-point combinators) are unrepresentable. §6.1/§6.3 show coarse-grained arena reachability permits cycles within one arena and cross-arena cycles.
- **Region-polymorphic higher-order functions:** `fix[T]` (§6.1) stores a recursive function in a coallocated cell and is polymorphic over `T` and over the arena `a`. Flint's `Fn(Vec<Type>, Box<Type>)` has no qualifier parameter, so a higher-order function cannot be abstract over which arena its argument lives in.

The paper's key claim for a system like Flint: unify lexical scoping (regions) with first-class flexibility (ownership) *without* a borrow checker. Sharing is free within an arena; cycles are allowed; deallocation is bulk (drop the arena).

---

## 4. Flow-insensitive nature — simpler than borrow checking, proven safe

- No borrow checker, no flow-sensitive effects, no move/borrow state machine. Reachability qualifiers are sets; checking is set inclusion and subtyping (§5.4).
- Deallocation reasoning is flow-insensitive too (§5.3, §7): scoped deallocation is guaranteed at scope exit via local-location tracking and observation filters `φ`, not via explicit kill effects. The static rule `t-refin` (non-escaping) plus dynamic local locations (`LC(t)`) and well-stepped terms ensure a reclaimed location is never reintroduced into observation (§5.3.3–5.3.5).
- Soundness: Progress (Theorem 5.10) and Preservation (Theorem 5.11) for `{A}<:♦`, and Progress/Preservation (Theorems 4.1/4.2) for `A<:♦`, all mechanized in Rocq (§5.5, §4.4, p.995 "All results are mechanized in Rocq"). Memory safety = no use-after-free: references to deallocated arenas may persist syntactically, but static typing ensures dereferencing them cannot touch dead memory (§2.3.3).

Trade-off acknowledged by the paper (§7): flow-insensitivity means over-approximation — some safe programs are rejected (e.g., a value that is dead after a branch is still "reachable" statically). Deallocation is guaranteed only for scoped arenas at scope exit, not for arbitrary mid-scope frees.

---

## 5. Concrete pros for Flint

1. **No borrow checker.** Regions + first-class values coexist via qualifiers, not via exclusive ownership. Flint's immutable values (already no aliasing mutation) make this cheaper than for a mutable language — cycles can't be created by mutation, only by coallocation, which the type system sanctions.
2. **Cyclic store structures.** Coarse-grained arena reachability relaxes telescoping (§2.2–2.3.3), so cyclic linked lists, fixed-point combinators, and multi-hop cycles are expressible and safely bulk-deallocated (§6.1, §6.3). Reference counting (which Flint's memory model doc rejects because cycles leak) is unnecessary.
3. **Event-driven kernel code.** Non-lexical arenas + closures capturing context = registration callbacks, state machines, and event loops that outlive their creator, with bulk reclamation when the registration handle is dropped (§6.2). Fits a freestanding kernel/bare-metal scheduler (`examples/bare/scheduler.fl`).
4. **Uniform granularity.** One mechanism handles per-cell tracking (first-class), per-scope tracking (second-class), and whole-arena bulk tracking (coallocation). No separate "stack vs heap" story.

---

## 6. Concrete cons / limitations

1. **Flow-insensitive imprecision.** Qualifiers over-approximate reachability, so safe programs can be rejected (§7). E.g., a reference used in one branch and dead after is still tracked in the join. No way to express "free this now" mid-scope without an effect extension.
2. **Checker extensions required.** `crates/flint-check` (types.rs, checker.rs) needs reachability qualifiers, qualifier inference, subtyping over qualifiers, capture analysis, and the `t-refin` non-escaping rule. This is a real, non-trivial change to the type checker.
3. **No type inference story yet.** The paper lists inference as open (§7): the "avoidance problem" (Jia et al. 2025b) — a variable named in a type becomes ill-scoped when its scope ends and needs explicit coercions, not implicit upcasting. Flint currently infers types; adding qualifiers means either requiring annotations or inventing an inference algorithm.
4. **Arena lifetime granularity.** A whole shadow arena lives until its scope exits (or until the program ends for non-lexical arenas). Memory is held for the longest lifetime in the region, not the average — same trade-off as today's single arena, but now visible and controllable.
5. **GC not eliminated, just optional.** The paper targets impure higher-order languages and keeps GC as an option within an arena (§7); for Flint's immutable, cycle-free-by-construction values the arena alone suffices, but adopting this doesn't remove the bump-allocator's "held too long" cost.
6. **Scope placement.** Scoped allocation must be translated so its lifetime aligns with block end (§5.2); mid-block `scoped` and scoped function arguments need a CPS-style lift. Flint's block-based codegen would need to respect that.

---

## 7. Implementation sketch

### `crates/flint-check/src/types.rs`

Add a reachability qualifier to types. Minimal concrete change:

```rust
/// Reachability qualifier: the set of regions a value may reach.
/// `Fresh` = ♦, not yet bound to a variable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Qual {
    Fresh,                 // ♦
    Set(Vec<RegionVar>),   // {r1, r2, ...}
}

/// A region variable, i.e. the name of a shadow arena.
pub type RegionVar = String;
```

Extend `Type`:

```rust
pub enum Type {
    // ... existing arms ...
    /// Reference to a block in an arena, annotated with reachability q.
    Ref(Box<Type>, Qual),
    /// Function type: params, return, and the capture qualifier q.
    FnQual(Vec<Type>, Box<Type>, Qual),
}
```

Keep `Array`, `Record`, `Option`, `Transient` as-is (they live inside arenas but need no qualifier of their own — the container's arena carries it). Add `Type::assignable` arms for qualifiers: `Fresh` is a subset of everything (fresh arg may be passed where a region is expected subject to sharing rules); `Set(a) <= Set(b)` iff `a ⊆ b`; aliasing upcast (`s <: r` when `s` aliases `r`, §2.1.2). A `Top` qualifier (`{cap}`, §8) lets a value escape scope without being dereferenceable — needed for `t-refin`'s `r3` case (§5.3.1).

### `crates/flint-check/src/checker.rs`

- **Environment:** `Ctx` gains a qualifier / region environment mapping each bound variable to its `Qual`, plus a store of region arenas.
- **`check_fn`:** collect free region variables of the body into the function's capture qualifier `q`; the function type becomes `FnQual(params, ret, q)` (§2.1.2). The body is typed under `q ⊆ φ` (§5.4).
- **`check_let` for `new Ref(t)`:** allocate a fresh region var `r`, type as `Ref[T]^Fresh`, record `r : Ref[T]^r` in context after binding.
- **`new Ref(t) at r`:** look up `r`'s qualifier `q_r`, type the new cell as `Ref[T]^{q_r}` (coallocation, same arena).
- **`new Ref(t) scoped` (core `ref t as x in b`):** introduce `x : Ref[T]^Fresh` in the context for the body only; apply `t-refin` — `x` must not occur in the return type or qualifier of the scope body (§5.3.1). Reject `r1 = x` and `r2 = new Ref(x)` as return values; allow upcast to `Top`.
- **`check_call`:** check the argument against the function's domain qualifier — `Fresh` domain requires contextual freshness/separation; concrete domain `q` permits overlap `q_arg ∩ q_fun ⊆ q` (§2.1.3, t-app/t-app♦). Substitute qualifiers at application.
- **Capture analysis:** when a closure is created, its qualifier is the set of free region variables it captures — this is what lets a callback escape its creator carrying its arena (§6.2).
- **`LC(t)` / local locations:** track which region vars are locally allocated so they can be removed from observation at scope exit (§5.3.5, Figure 14). Needed only if scoped deallocation is implemented; otherwise `t-refin` static non-escaping suffices for safety.
- **Diagnostics:** new error codes for escape (`E_ESCAPING_SCOPED_REF`), qualifier mismatch (`E_QUALIFIER_SUBSET`), freshness violation (`E_FRESHNESS_VIOLATION`).

### `crates/flint-codegen/src/emit.rs` and runtime

- Codegen becomes arena-aware: each block allocation targets a specific arena handle rather than the single global `arena()`. An arena value is a runtime pointer to an arena control block (base + bump cursor), passed implicitly or as a hidden parameter.
- `new Ref(t)` → call `flint_rt_alloc` on the current arena; `new Ref(t) at r` → use `r`'s arena handle.
- Scoped allocation → bump-allocate within the scope, then emit `arena_reset` (or a sub-region reset) at scope end / block end. This requires tracking stack depth of arenas so the reset unwinds to the right cursor — i.e., a stack of arena checkpoints, matching the two-dimensional store's `(ℓ, o)`.
- Non-lexical arenas: arena control blocks are themselves heap objects (or bump-allocated out of a parent arena), so an arena can outlive its creator and be captured in a closure. The single global `GUEST_ARENA` becomes one root arena; shadow arenas are sub-arenas carved from it or from each other.
- Layout: records/blocks keep fixed field offsets from the resolved type (already true), but now each block also carries its arena identity so cross-arena references are just ordinary pointers with a static qualifier check at compile time — no runtime tag needed (the paper erases qualifiers at runtime; safety is static).

Minimal first step (no scoped deallocation yet): add `Ref[T]^q` and `FnQual` to types, capture analysis and qualifier subtyping to the checker, and let all allocation go into one arena with a qualifier. That gives first-class escaping references and region polymorphism without changing emit.rs at all. Scoped arenas + `at r` coallocation require the emit/runtime changes above.

---

## 8. Novelty assessment

- **Recency:** arXiv:2509.04253 v3 is dated 28 Mar 2026; published at SPLASH 2026 / OOPSLA; ~4 citations already (DL ACM 10.1145/3798254). This is current research, not textbook material.
- **Adoption status:** Not adopted by any mainstream systems language. Rust uses ownership/borrow checking (tree topology, no cycles, no first-class escaping arenas). Cyclone/ML Kit use regions but with explicit region handles and flow-sensitive enter/exit (§8). Verona's Reggio combines regions with reference capabilities but requires explicit region focus (§8). Prior reachability types (Wei et al. 2024 POPL; Bao et al. 2021 OOPSLA; Deng et al. 2025) track individual references only and cannot express cycles or bulk deallocation. This paper is the first to unify non-lexical arenas, scoped stack discipline, and coarse-grained grouped reachability in one type system, proven in Rocq.
- **For Flint:** Adopting it would be a genuine novelty — a freestanding, no-libc, x86-64 systems language with immutable values and arena-only memory, using reachability types instead of a borrow checker. No mainstream language combines these. The main risks are the open inference problem (§7) and the checker implementation effort (Section 7 above), not a lack of theoretical foundation.

**Bottom line:** the paper gives Flint a concrete, formally proven path from its current single 2 MiB bump arena to first-class escaping resources, cyclic structures, and region-polymorphic higher-order functions — without a borrow checker — at the cost of extending `crates/flint-check` with reachability qualifiers and making `emit.rs`/runtime arena-aware.