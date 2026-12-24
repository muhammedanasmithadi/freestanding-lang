# Flint Codegen Performance Measurements
# Generated: $(date)
# All measurements taken with valgrind callgrind (Ir = instructions executed)
# All optimizations enabled (current state of main branch)

| Benchmark         | Ir (Instructions) | Description                              |
|-------------------|-------------------|------------------------------------------|
| str_eq.fl         | 1,327             | String equality comparisons (10 cases)   |
| str_concat.fl     | 6,027             | String concatenation (10 cases)          |
| float_ops.fl      | 11,414            | Float arithmetic (add/sub/mul/div/cmp)   |
| arith_identity.fl | 1,876             | Integer arithmetic identity folds        |
| loop_unroll.fl    | 8,414             | Loop unrolling (trip counts 1-16)        |
| combined.fl       | 3,758             | Combined: all optimized paths together   |
| float_array.fl    | 12,584            | Element-wise [float] op [float] (SSE)    |

## Optimization Summary

### Peephole folds (fold_arith_identity)
- addq $0 → delete
- subq $0 → delete  
- imulq $1 → delete
- imulq $2 → shlq $1
- imulq $0 → movq $0
- imulq $-1 → negq
- orq $0 → delete
- xorq $0 → delete
- andq $0 → movq $0
- andq $-1 → delete

### Inlined runtime calls
- flint_rt_fadd/fsub/fmul/fdiv → addsd/subsd/mulsd/divsd (SSE)
- flint_rt_flt/fgt/feq → ucomisd + setcc (SSE)
- flint_rt_fneg → xorq sign bit flip
- flint_rt_str_eq → byte-by-byte comparison loop
- flint_rt_str_cmp → byte-by-byte lexicographic loop
- flint_rt_copy_bytes → byte copy loops (in string_concat)

### Element-wise float array operations (SSE)
- [float] op [float] → [float]: addpd/subpd/mulpd/divpd packed + scalar tail
- [float] op [float] → [bool]: ucomisd + setcc per element
- Array header layout: [data_ptr at +0, length at +8]

### Other optimizations
- Loop unrolling for fixed-count for loops (trip ≤ 8)
- flint_rt_str_len constant folding (movq $len, %rax)
- Float trap semantics: NaN, div-by-zero, non-finite, -0.0

## Measurement Changes Since Last Baseline

| Benchmark | Before | After | Change |
|-----------|--------|-------|--------|
| loop_unroll.fl | 8,658 | 8,414 | -244 (-2.8%) |
| combined.fl | 3,785 | 3,758 | -27 (-0.7%) |

Loop unrolling and float array inlining reduce instruction counts by removing compare, branch, increment, and jump-back instructions per iteration, and replacing runtime calls with inline SSE instructions.

## Measurement Methodology

Each benchmark is compiled with `flintc --run` and executed under
`valgrind --tool=callgrind --collect-jumps=yes`. The "Ir" metric
represents total instructions executed.

To measure the impact of a specific optimization:
1. Disable the optimization in crates/flint-codegen/src/emit.rs
2. Rebuild flintc
3. Re-run all benchmarks with ./ab.sh
4. Compare Ir counts against this baseline

## Baseline Reference (from checkpoint)

The checkpoint notes:
- Baseline Ir before allocator: 62,744,110
- After str_len+str_at+float inlining: 56,409,924 (−10.1%)
- Largest runtime hotspot: `extract` ~50.7M Ir

These benchmarks measure individual language features at a smaller scale.
For whole-program measurements, use the examples in examples/stress/ and
examples/codegen/ with the same callgrind methodology.
