# Igel performance follow-up, 2026-11-05

A forced full workspace build now takes **26.58 s instead of 37.76 s** (medians
of three alternating samples), with **220 compiled and zero cached** every time.
The large generated workspace's app-edit build takes **1.04 s instead of 1.73 s**;
its app-edit check takes **798 ms instead of 1.43 s**. Unread-file changes no
longer trigger compilation: the large workload improves from **2.99 s to 60 ms**.

The original [attached report](../igel-bench-results/2026-11-04-2107/report.md)
is retained. The new [full report](../igel-bench-results/2026-11-05-performance/report.md)
and [machine-readable results](../igel-bench-results/2026-11-05-performance/results.json)
cover all 20 scenarios on all three workloads, with no failures. Its geometric
mean across the 57 time measurements is **1.5× faster than Cargo**. This is a
mixed result, not a claim that every scenario is faster: app-edit builds/checks
still lag Cargo, and tiny edit latency is essentially unchanged.

## Real workspace

Both saved and updated release hosts compiled the same final source, using
embedded urc. Three before/after pairs alternated order, with fresh target
directories, offline/locked dependencies and artifact restoration disabled.

| Measurement | Before | After | Before / after |
| --- | ---: | ---: | ---: |
| Whole command | 37.76 s | 26.58 s | 1.42× |
| Parse, expand and resolve | 6.03 s | 4.34 s | 1.39× |
| Body expansion | 2.39 s | 547 ms | 4.37× |
| hyprlnk native emission | 3.91 s | 1.33 s | 2.94× |
| igl native emission | 11.87 s | 4.91 s | 2.42× |

The complete command uses 29.6% less wall time. Native emission includes demanded
MIR construction and machine-code generation. These are shared-frontend phase
measurements; they do not include a separate resolver time per executable.
All 18 generated-tool `--version` checks passed (three tools, six builds).
Three cached repeats compiled zero units and restored all 220; their command
latencies were 342, 95 and 110 ms (median 110 ms).

The hosts were built by rustc; generating and smoke-testing their native outputs
does not establish complete native self-hosting. Existing runtime/standard-library
gaps and urc's incomplete borrow/lifetime checking remain outside this change.

## Matched generated workloads

The saved pre-change host ran six selected scenarios on all three workloads.
The updated host ran the full suite with the same repetition settings: three
expensive runs, five cheap runs and one unrecorded cheap warm-up. Each tool uses
its own generated checkout and Igel uses a private CAS. Cold samples clear
project outputs and that CAS. OS/SDK caches and urc's compiler platform-runtime
adapter cache are warm; these are not new-machine provisioning measurements.

| Measurement | Before | After | Less wall time |
| --- | ---: | ---: | ---: |
| Tiny: unread file edit | 516 ms | 31 ms | 94.1% |
| Medium: unread file edit | 1.05 s | 42 ms | 96.0% |
| Large: unread file edit | 2.99 s | 60 ms | 98.0% |
| Medium: cold build | 1.33 s | 985 ms | 25.8% |
| Large: cold build | 3.37 s | 2.31 s | 31.4% |
| Large: cold check | 2.89 s | 2.01 s | 30.6% |
| Large: app edit + build | 1.73 s | 1.04 s | 40.0% |
| Large: app edit + check | 1.43 s | 798 ms | 44.0% |
| Large: unchanged build | 81 ms | 58 ms | 28.0% |

The benchmark comparison reports no regressions beyond its noise/10% threshold,
using Cargo as a control. Tiny unchanged-build latency rose from 28 to 40 ms,
while its Cargo control rose from 28 to 39 ms. Tiny app-edit latency remains
about 0.5 s. The original report's cold samples have coefficients of variation
of 120–177%; the fresh controlled baseline here is the comparison for this
change. Do not mix those historical cold medians with the new measurements.

## Changes

- URC records selected modules, missing module-file alternatives, `include!`,
  `include_str!`, `include_bytes!` and compile-time environment reads per producer.
  Igel keys local units by those inputs instead of every file in their package.
  Previously unsupported external urc versions keep conservative package keys.
- Shared compilation learns these records only after successful validation, then
  recomputes dependency keys in topological order before publishing artifacts.
  Build-script outputs and diagnostics follow the final keys. Per-crate dep-info
  is emitted before metadata so pipelined consumers see the final producer key.
- Body expansion keeps the producer directory active across consecutive
  definitions, eliminating repeated cwd queries and directory changes. Module
  and procedural-macro paths keep their producer-specific contexts.
- Macro resolution retries its pending frontier rather than rescanning completed
  invocations on every fixed-point round.
- Native emission uses a bounded per-thread layout cache in front of the shared
  lock. Unique context identities prevent reuse across targets or recycled
  context addresses. Successful layouts are retained; errors are not cached.
- Progress now reports actual expansion and checking starts in addition to
  resolving and native emission. Completion remains provisional until the whole
  shared compilation succeeds.

## Validation

Passed: 154 common/compiler/scheduler/benchmark unit tests; 13 Igel native
integration tests; 53 compiler regressions; the compiler batch test; layout-cache
context/target/concurrency regression; metadata determinism test; 11 native ABI
tests; and 87 native programs at both O0 and O2. A final targeted check verifies
complete dep-info precedes metadata and provisional outputs disappear on failure.
Debug and release Igel binaries were rebuilt.

New integration coverage checks that notes stay cached, nested modules and
included text rebuild, newly introduced includes update the read set, and
compile-time environment changes rebuild. It exercises shared and per-crate
compilation and executes the resulting binaries after each change.

## Reproduction and retained evidence

```sh
cargo build --release -p igel-cli -p igel-bench --offline
# Use a distinct target directory per sample; alternate saved/updated hosts.
target/release/igl build --compiler urc --offline --locked --rebuild-all \
  --timings --target-dir .igel/perf-2026-11-05/reproduce

target/release/igel-bench run --suite full --compiler urc \
  --igl target/release/igl --runs 5 --runs-heavy 3 --warmup 1 \
  --out igel-bench-results/2026-11-05-performance --keep-work
```

Local raw commands, exit statuses, binary SHA-256 identities, per-sample phase
timings and runtime checks are in
[the root comparison](../.igel/perf-2026-11-05/root-comparison.json).
The saved baseline is `.igel/perf-2026-11-05/igl-before`.
The [baseline synthetic data](../.igel/perf-2026-11-05/before/results.json),
[normalized comparison](../.igel/perf-2026-11-05/comparison.txt),
[cached repeats](../.igel/perf-2026-11-05/root-warm.json), validation logs and
profiling captures are retained in the same local experiment directory.
