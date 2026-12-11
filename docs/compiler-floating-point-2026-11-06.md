# Floating-point compiler correctness, 2026-11-06

This pass fixes native compilation failures, incorrect float values and a dangling
reference found while extending boxed callback support. It continues the
[compiler cleanup work](compiler-cleanup-2026-11-06.md).

## Correctness changes

`assert_eq!(8.5f64, 8.5f64)` previously failed during constant evaluation. Float
literals, negation, arithmetic, comparisons and numeric casts now work in
promoted constants. The scalar evaluator and typed constant interpreter share
float operations and casts, including IEEE NaN comparisons, signed zero and
saturating float-to-integer conversions. Narrow integer results are masked to
their destination width.

Floating literals are parsed directly at their inferred precision. Parsing an
`f32` literal through `f64` could round twice and produce the adjacent float.
This also applies to integer-looking literals such as
`9223372586610589697f32`: the lexer classifies them as integer tokens, but their
type requires float parsing. Large decimal literals with float suffixes no
longer depend on fitting into a `u128` first.

Cast inference preserves rustc's distinction between a float literal or block
tail and a binary expression, branch or generic call. An unsuffixed literal
cast to `f32` receives a float hint; an explicit `f64` literal still rounds to
`f64` first. Early constant evaluation defers unknown precision to typed MIR.
Integer cast destinations do not constrain the operand's branch types.

Immutable float expressions that qualify for promotion are emitted into the
constant pool. Previously `fn value() -> &'static f64 { &(1.25f64 + 2.5f64) }`
could return a pointer into its expired stack frame. A reproduction overwrites
the old frame and checks the returned value. Existing no-Drop and Freeze gates
remain in place; integer arithmetic promotion is unchanged.

Unsupported `f16` and `f128` literals fail with a diagnostic and emit no object,
for both decimal and integer-looking spellings. Their implementation remains
unfinished.

## Validation

The saved before compiler fails all four minimal reproductions: promoted float
assertions fail to compile, the two literal-rounding checks abort, and the
returned-reference check reads overwritten stack data. Rustc and the updated
compiler pass all four. Commands and results are recorded in
`.igel/float-constants-2026-11-06/final-repros.json`.

Two permanent native programs cover midpoint and subnormal rounding, integer
spellings, inference, promoted aggregates, signed zero, NaN comparisons and
casts. The boxed callback fixture again uses a float `assert_eq!` directly.
The ABI suite also links the new programs for both Apple architectures.

All 15 Igel native integration tests pass. The new test checks precise floats
and promoted tables across a dependency boundary, a cached rebuild and an
edited dependency, with shared frontend batching both enabled and disabled.
The configured upstream `std` metadata probe still succeeds with the existing
source dependency interfaces and `backtrace_in_libstd` configuration.

Final validation passed:

- 98 run-pass programs at both O0 and O2: 196 executions.
- 54 compile regression tests and 15 invalid Rust comparisons against rustc.
- 39 compiler workspace unit tests and 11 native ABI tests.
- Float precision rejection, named opaque types, batch compilation, sysroot,
  layout caching and source metadata integration tests.
- All 15 Igel native integration tests.
- Formatting and whitespace checks for the changed compiler files.

The compiler and Igel suite logs, reference comparisons, configured metadata
probe and frozen before/after binaries are under
`.igel/float-constants-2026-11-06/`. Earlier intermediate measurements are
preserved separately with an `initial-` prefix.

## Build measurements

Three alternating before/after pairs rebuilt the complete workspace into fresh
target directories, offline and locked. No compiler builds or test suites ran
alongside the measurements. Each command compiled **220 units with zero cache
hits**. All six commands and all **18** generated-tool version checks passed.
The before binary was frozen before this float work; this comparison measures
this pass, not the cumulative improvement over the original benchmark report.

| Measurement, median | Before this pass | After this pass |
| --- | ---: | ---: |
| Complete workspace command | 24.286 s | 24.956 s |
| Shared parse, expansion and resolution | 4.532 s | 4.380 s |
| Shared type checking | 2.990 s | 3.046 s |
| hyprlnk MIR + native emission | 1.131 s | 1.172 s |
| igl MIR + native emission | 4.080 s | 4.045 s |

The whole-command median is **2.8% higher**. Sample ranges overlap
(23.974–25.547 s before, 24.140–26.598 s after). These results do not demonstrate
a further compile-speed gain; this pass fixes correctness. Native emission of
the largest tool remains around four seconds. The resolving phase remains a
material part of the build and needs further optimization.

Frozen binaries, hashes, commands, phase timings and raw results are preserved
in `measurements.json`, `measure-final.py` and `final-*.log` under the experiment
directory. Intermediate pre-final runs are preserved with an `initial-` prefix.

Subsequent cached probes compiled zero units in all six runs, with a median
around 0.19 s for both binaries. An initial probe without `--timings` rebuilt
six units unexpectedly; its cause remains unresolved. That observation is
preserved in `initial-warm-cache-probe.txt` alongside `warm-cache.json` and is
not counted as a successful no-op.

## Scope

These changes improve supported native Rust programs; they do not complete Rust
support. General borrow checking and promotion, panic unwinding, full native
upstream `std`, and compiler self-hosting remain unfinished. The configured
metadata probe is not a full native build of upstream `std`.
