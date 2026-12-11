# Native callbacks and compiler cleanup, 2026-11-06

This completes the [boxed callback and ownership work](compiler-boxed-once-2026-11-05.md).
Boxed `FnOnce` callbacks now execute, moved-out boxes free their allocations,
and partially moved closures destroy their remaining captures. Allocator and
destructor counts agree with rustc, including nonzero-sized custom allocators.

## Cleanup analysis

Projected-move analysis is now lazy. The compiler builds its move index only
when a box or closure needs separate ownership states. Functions with no such
values avoid the extra scan and allocation. The temporary index is released
before rewriting the control-flow graph.

Ordinary boxes retain one cleanup state. Move-out sites separately track their
contents and allocation; cleanup does not destroy transferred contents again.
The rejected preliminary root prepass is preserved only in the measurement
artifacts and is absent from the final implementation.

## Compiler-only measurements

A captured workspace batch provides identical source interfaces, producer
environments, thread count and linker for all compilers. It contains **199
source units**, with three native tools emitted per run. Three rotated rounds
compare the compiler before boxed-callback support, the correct implementation
with eager move analysis, and the final lazy implementation. Host build scripts
and proc-macro compilation are outside these timings.

| Measurement, median | Before boxed callbacks | Eager analysis | Final lazy analysis |
| --- | ---: | ---: | ---: |
| Complete shared compiler batch | 12.467 s | 12.521 s | 12.691 s |
| hyprlnk MIR + native emission | 1.141 s | 1.156 s | 1.157 s |
| igl MIR + native emission | 4.002 s | 4.029 s | 3.992 s |

The ranges overlap. These measurements **do not establish a further compile-speed
gain**. They show the additional native language support without a substantial
change in the measured emission medians. All nine compiler runs succeeded;
all **27** emitted-tool `--version` checks passed.

The reproducible capture and measurement scripts, frozen compiler binaries,
commands, hashes and raw results are under `.igel/cleanup-2026-11-06/`.

## Complete builds and caching

Three alternating before/after pairs also rebuilt the complete workspace into
fresh targets, offline and locked. All **six** commands compiled **220 units with
zero cache hits**, and all **18** generated-tool version checks passed. These
commands include rustc host build scripts and procedural macros.

| Measurement | Before boxed callbacks | Final implementation |
| --- | ---: | ---: |
| Complete workspace command, median | 23.508 s | 23.933 s |
| hyprlnk MIR + native emission, median | 1.149 s | 1.145 s |
| igl MIR + native emission, median | 4.054 s | 4.009 s |

The complete-command median is 1.8% higher; this pass provides no demonstrated
whole-build speedup. The three samples in each group overlap. The final native
emission medians are close to the previous compiler's measurements.

Three subsequent unchanged builds compiled zero units and restored all 220 from
cache in **443, 95 and 93 ms**. Raw results are in `measurements.json` and
`warm.json`. Igel's debug and release binaries and standalone urc are updated.

## Correctness checks

- **96** native run-pass programs at both optimization levels: **192 executions**.
- **54** compiler regressions and **15** invalid-program comparisons with rustc.
- **39** compiler workspace unit tests and native ABI checks for both Apple
  architectures; cross-linking executes only the host architecture.
- **14** Igel native integration tests, including cross-crate boxed callbacks,
  cache reuse and producer edits in both batch modes.
- Source-metadata, batch, layout-cache and sysroot tests pass.
- The configured upstream `std` metadata probe still succeeds.

The unboxing leak reproduction is in
`.igel/dyn-once-2026-11-05/unbox-leak-comparison.json`: the saved compiler records
one allocation and zero deallocations; rustc and updated urc record one of each.
The callback tests also cover large captures and returns, function pointers,
zero-sized destructors, floating-point arguments and consuming `Fn`/`FnMut`
supertrait calls.

Full Rust conformance, borrow/lifetime checking, panic unwinding, native upstream
standard-library support and complete compiler self-hosting remain unfinished.
