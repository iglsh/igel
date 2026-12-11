# Further compiler optimization and Rust compatibility, 2026-11-05

This follows the [earlier performance pass](performance-2026-11-05.md).
Native generation time is now **12% lower for hyprlnk and 15% lower for igl**.
The whole-workspace command remains around 25 seconds: its median changed by
less than 1%, within the samples' variation. The main result of this pass is
faster native emission together with concrete Rust correctness fixes.

## Matched performance measurements

Three alternating before/after release-host pairs compiled the same final Rust
source into fresh target directories, offline and locked, with `--rebuild-all`.
Every sample compiled **220 units with zero cache hits**. All 18 generated-tool
version smoke checks passed. Host build scripts and procedural macros use rustc;
target compilation uses embedded urc. OS, SDK and platform-runtime adapter
caches were warm. This measures completed builds, not time to a compiler failure.

| Measurement | Before median | After median | Less wall time |
| --- | ---: | ---: | ---: |
| Whole workspace command | 25.158 s | 24.936 s | 0.9% |
| hyprlnk native emission | 1.321 s | 1.161 s | 12.1% |
| igl native emission | 4.838 s | 4.130 s | 14.6% |

Emission includes demanded MIR construction and machine-code generation. The
whole-command samples overlap; they do not establish a reliable overall build
speed advantage. Three unchanged root builds restored all 220 units with zero
compiled; their wall times were 341, 97 and 95 ms (median 97 ms).

A focused large-workspace benchmark also passed all five scenarios: cold build,
unchanged build, app edit/build, app edit/check and unread-file edit. It used
three measured repetitions per scenario and a cheap warm-up, separate checkouts,
a private Igel CAS and an alternating Cargo control. Cold-build medians changed
from 2.43 to 2.29 seconds. Edit and unchanged-command latencies are essentially
unchanged; this pass does not solve the remaining Cargo advantage on app edits.
The normalized comparison reports no regressions at its noise/10% threshold.

The implementation removes repeated full scans of `Drop` implementations from
structural drop analysis and code generation, using the existing ADT impl index
and retaining a fallback for unindexed/alias headers. Native symbol and concrete
call-resolution caches use 32 separate locks instead of one shared lock. Hot
thread-local layouts own their Arc counters, reducing reference-count cache-line
contention between emitters. Query computation stays outside cache locks.

## Rust correctness fixes

### Opaque macro item names and definition scopes

Repeated `macro` expansions may introduce separate private items with the same
spelling. URC previously rejected the upstream standard library's generated
`DLSYM` statics as duplicate definitions. Module bindings and pending imports
now retain normalized item syntax contexts. Qualified lookups, associated-item
lookups and glob propagation preserve those contexts. Semi-transparent
`macro_rules!` items retain their existing collision rules.

Definition-site lookup also preserves function block scopes. Upstream std's
locally defined macros can now see the `SpecPushTo` and `SpecToOsString` traits
around their definitions. Native regression coverage includes repeated statics,
imports and re-exports, caller shadowing, qualified trait calls and block-local
traits. Invalid programs still fail for leaked opaque names, duplicate names
inside one expansion and repeated semi-transparent definitions.

### Qualified trait defaults

`<Type as Trait>::method` now applies the trait's declared type/const defaults.
`Trait::method` still permits value-path inference, and an explicit `_` requests
inference in either spelling. Missing required arguments produce E0107.

This fixes observable wrong code: when both `Compare<Value>` and
`Compare<&Value>` exist, an omitted default could previously be inferred from an
extra argument reference, selecting the wrong implementation. The old compiler
panics on a minimal valid reproduction; rustc and the updated compiler execute
it correctly. The expanded regression also covers two const-generic
specializations that the old compiler rejected. Tests distinguish defaults,
explicit inference and unqualified inference.

### Union places

Plain union-field writes and taking raw field addresses no longer incorrectly
require an unsafe block. The exception applies only to the exact written or
addressed expression. RHS reads, reference borrows and compound assignments
still require unsafe. This removes the spurious diagnostic for the valid write
in upstream `std::sync::LazyLock`.

### Bounded test execution

The compiler fixture helper and native run-pass harness now bound compilation
to 120 seconds and generated programs to 15 seconds. The shared driver captures
stdout/stderr in separate files, preserves exit status, kills and reaps timed-out
children, and cleans up captures, including failed spawns. Its tests exercise a
stuck process, output larger than pipe capacity on both streams, and a missing
executable. This prevents these corpus tests from hanging CI indefinitely.

## Validation and remaining compatibility work

Passed on Apple arm64:

- 53 existing compiler regressions; nine additional invalid-program cases checked
  against both rustc and urc; and the three bounded-driver tests.
- All **90 native programs at O0 and O2** (180 compile/execute checks), including
  three new programs whose golden output was checked with rustc.
- 11 native ABI tests, three native dependency tests, filesystem/process tests,
  procedural macros, and both native test-harness tests.
- All 13 Igel native integration tests, including shared/per-crate read sets,
  failed-build cache isolation, duplicate producers and backend separation.
- 39 compiler-workspace library tests, including concurrent sharded-cache keys
  and replacement behavior, plus the batch, layout-cache, metadata determinism
  and four installed-source/sysroot regressions.
- Debug and release Igel builds; formatting and whitespace checks.

The recorded upstream std probe now passes resolution and HIR lowering and
reaches type checking. It still reports **24 diagnostics**, including opaque
closure/call-trait inference and backtrace-related type resolution. The prior
probe stopped at the duplicate `DLSYM` static before reaching those checks.
This diagnostic count belongs to the recorded source/configuration; it is not
a Rust conformance percentage. Full upstream std, borrow/lifetime checking and
native Igel self-hosting remain unfinished.

## Reproduction and raw evidence

```sh
cargo test --offline --manifest-path urc/Cargo.toml --test compatibility \
  --test driver_deadlines --test compile --test sysroot --test batch \
  --test layout_cache --test source_metadata
cargo test --offline --manifest-path urc/Cargo.toml --test run_pass \
  --test native_abi --test native_dependencies --test proc_macros \
  --test process --test filesystem --test test_harness
cargo test --offline --manifest-path urc/Cargo.toml --workspace --lib
cargo test --offline -p igel-cli --test urc_native

# Alternate the saved and updated hosts, with a fresh directory per sample.
target/release/igl build --compiler urc --offline --locked --rebuild-all \
  --timings --target-dir .igel/perf-stability-followup/reproduce
```

[Raw measurements](../.igel/perf-stability-followup/measurements.json) include
commands, exit statuses, binary SHA-256 identities, phase timings and smoke
checks. The [focused benchmark](../.igel/perf-stability-followup/bench-after/report.md),
[comparison](../.igel/perf-stability-followup/comparison.txt),
[warm repeats](../.igel/perf-stability-followup/warm.json), validation logs and
[upstream std command](../.igel/perf-stability-followup/upstream-std-latest.json)
are retained in the same local directory. Saved baseline executables are
`igl-release-before`, `igl-before` and `urc-before` there.
The [wrong-code reproduction](../.igel/perf-stability-followup/wrong-code-reproduction.json)
retains the exact minimal source and before/rustc/after compile and execution results.
