# Performance & Resource Management

Latest development: [urc correctness roadmap](../urc/ROADMAP.md) and
[indirect assignment cleanup](../urc/docs/indirect-cleanup-2026-11-06.md).
Performance tuning is deferred while language and runtime correctness are developed.
The native compiler now passes the original small-program crash probe;
std-based compiler-host release gates remain open.

Previous compiler validation: [floating-point correctness](compiler-floating-point-2026-11-06.md).
This fixes literal rounding, promoted float constants and dangling references,
and adds compiler and Igel dependency-cache coverage.

Previous measurements: [native callbacks and lazy cleanup analysis](compiler-cleanup-2026-11-06.md).
The controlled compiler-only comparison does not establish a further speed gain;
the new native callback and ownership tests pass.

Native compiler work: [boxed consuming callbacks and ownership cleanup](compiler-boxed-once-2026-11-05.md)
supports boxed `FnOnce` calls and fixes allocation and partial-capture leaks.

Earlier compatibility work: [named opaque types and closure inference](compiler-opaque-aliases-2026-11-05.md)
makes the configured upstream `std` metadata probe pass, adds hidden-type cycle
diagnostics and extends native and rustc comparison coverage.

Earlier compiler work: [further optimization and Rust compatibility](compiler-optimization-and-stability-2026-11-05.md)
cuts native generation time by another 12–15% and fixes opaque macro items,
qualified trait defaults and safe union writes. Whole-workspace latency remains
near 25 seconds in this follow-up; the report distinguishes the phase gains.

Earlier measurements: [2026-11-05 performance follow-up](performance-2026-11-05.md).
The full rebuild median fell from 37.76 to 26.58 seconds; large-workspace app-edit
build/check latency fell by 40–44%, and unread-file edits now stay cached.
The report includes the new full benchmark suite and the remaining Cargo gaps.

Igel is engineered to maximize hardware efficiency across CPU cores, memory bandwidth, and disk I/O, transforming how fast large Rust projects compile.

Instead of idling cores while long dependency chains compile, Igel overlaps pipeline stages, schedules critical paths first, and throttles concurrency dynamically to keep your system responsive.

## Whole-Machine Saturation

### Dynamic Jobserver Coordination

By default, Igel allocates approximately 1.3 compiler worker jobs per physical core (`build.jobs`). All `rustc` instances, build scripts, and native C/C++ compilers share a single internal GNU jobserver token pool:
- When a large compilation reaches codegen at the end of a build, it can borrow idle tokens for codegen threads without exceeding system thread budgets.
- Token borrowing is non-blocking: a newly scheduled compilation step immediately claims an idle slot or borrows forward, ensuring that the critical compilation path never queues behind secondary code generation.

### Metadata Pipelining

Compilation steps do not wait for dependencies to finish linking or emitting object files. The moment a dependency emits its lightweight `.rmeta` metadata interface, dependent crates begin compilation in parallel.

Build scripts (`build.rs`) run as discrete execution stages as soon as their host build-dependencies link, compiling concurrently with unrelated target dependencies across your workspace.

## Intelligent Memory Pressure Management

A common issue during heavily parallel builds on high-core machines is running out of physical RAM and triggering swap storms or the kernel OOM killer.

Igel prevents out-of-memory crashes through active telemetry:
- **Real-Time Memory Monitoring**: Before spawning an additional compiler process, Igel queries system memory availability (`MemAvailable` on Linux, kernel memory pressure on macOS).
- **Adaptive Admission Control**: If physical memory is constrained, Igel delays scheduling new jobs until active compilation units finish and free their memory.
- **Learned Peak Memory Tracking**: Igel measures each crate's peak memory usage via `wait4` and records it across runs. A crate known to require 2 GiB will wait until 2 GiB of RAM is free rather than spawning alongside three other memory-heavy units.
- **Low-Priority Scheduling**: Setting `build.low-priority = true` (or running `igl watch`) schedules compiler processes with lower OS scheduling priority (`nice`), keeping your desktop UI and editor completely smooth during full builds.

## Eliminating Build Bottlenecks

### Identifying the Critical Path

When a build takes longer than 10 seconds and leaves more than 40% of CPU cores idle, Igel automatically prints the exact chain of dependent crates that restricted parallelism:

```text
note: build bottleneck: unicode-ident → proc-macro2 → syn → tracing → hyper → app
```

### Visual Timelines and Chrome Traces

Generate interactive performance profiles:

```bash
# Generate build timeline and Chrome trace
igl build --timings
```

This generates two detailed diagnostic artifacts:
1. **Interactive HTML Timeline** (`.igel/timings/igel-timing.html`): Displays an interactive Gantt chart of every crate's compile duration, highlighting the critical bottleneck path and concurrency saturation over time.
2. **Perfetto / Chrome Trace** (`.igel/fingerprints/trace.json`): Open in [Perfetto UI](https://ui.perfetto.dev) or Chrome (`chrome://tracing`) for thread-level execution timelines and system call inspection.

## URC profiling

The earlier [actual root-build measurements](../urc/docs/root-workspace-performance-2026-11-04.md)
use `igl b --compiler urc` from this repository: 38.90 s with all 220 units
compiled, then 0.15/0.10/0.10 s with all 220 cached. Matched successful forced
rebuilds took 73.95 s per crate versus 33.44 s with sharing, a 2.21× improvement.
Subsequent [live progress and runtime work](../urc/docs/native-runtime-and-progress-2026-11-04.md)
fixes tool startup and native linking, but full native Igel self-hosting remains
unfinished. The timings above describe the earlier compiler snapshot. Older
checks and synthetic results below retain their original scope.

Use `igl check --compiler urc --offline --locked --rebuild-all --timings` to
measure workspace checking without restoring compiled artifacts. Compare the
compiled/cached counts as well as elapsed time; a warm cache is a different
measurement. Replay an individual compiler invocation with `--urc-time` for
phase timings, or `URC_SLOW_TYPECK=100` to report bodies taking over 100 ms.

On 2026-10-29, replaying the same `hyper-util` metadata-check invocation on this
Apple Silicon development machine took **218.46 seconds before the fixes and
5.69 seconds after**, using one compiler thread in both runs. Its type-checking
phase fell from 214.07 seconds to 1.69 seconds. This is an individual-crate
measurement, not a general speed comparison with rustc or a native self-build.

The full workspace check with `--rebuild-all` passed in **74.37 seconds: 219
compiled, zero cached**. The previous workspace check took 576.76 seconds while
compiling 162 units and reusing 57, so these runs have different cache counts;
the faster run rebuilt more units. These two measurements ran in the workspace
sandbox. With access to the normal home-directory CAS, a subsequent run compiled
all 219 units in 46.40 seconds and the immediate repeat reported **0 compiled,
219 cached, 0.08 seconds** of execution. The sandbox blocks writes to that CAS,
so warm-cache behavior must be measured with permission to write it. Execution
times reported by Igel exclude dependency resolution and graph planning.

The main bottleneck was repeated `Send`/`Sync` evaluation through the HTTP/2 type
graph. The solver now retains independent successful proofs when an enclosing
proof remains unresolved, tracks dependencies on coinductive ancestors, and
reuses ambiguous answers only with the same inference state, recursion budget,
active ancestors and cached proofs. Inference rollback restores state identities;
different speculative branches cannot reuse identities just because their
variable indices match. Evaluation uses the same depth limit as selection.

The embedded development build also optimizes the compiler's supporting
libraries, including the allocator, hash tables and Rayon runtime, plus the
executable crate that instantiates the compiler entry point. Optimizing
only the `urc-*` crates left the embedded compiler slower than the standalone
development build. Igel fingerprints the urc executable's contents so a rebuilt
compiler invalidates previous compilation results even when its version string
does not change.

Further Apple-backend bring-up reduced a forced 219-unit check to **32.18 seconds**
with zero cached units, and the embedded `hyper-util` replay to **1.78 seconds**.
Dependency bodies are omitted from HIR when only signatures are needed; const,
async and opaque-return bodies remain available. Diagnostic paths are constructed
and cached on demand instead of eagerly allocating paths for every dependency
definition. Native codegen also deduplicates newly requested instances correctly
and stops traversing incomplete MIR after an error.

URC still reads dependency source through its metadata format. Native Apple
arm64 and Intel macOS code generation exists, with 47 native run-pass programs at that revision
executed on Apple Silicon, optimized C ABI tests and an embedded-linker workspace
test. The timings above concern frontend checking. Formatting and literal-pattern
MIR now execute in native tests; async MIR, inline assembly and remaining runtime
gaps still prevent a complete native Igel self-build.

## Cargo/rustc comparison

Reproduce the end-to-end comparison with:

```sh
cargo build -p igel-cli --offline
python3 bench/compare_compilers.py --mode check --warm-runs 9
python3 bench/compare_compilers.py --mode build
```

The runner measures subprocess wall time, including startup, resolution, planning
and compilation. Each invocation uses fresh, separate target directories; Igel's
cold run uses `--rebuild-all`, and warm runs alternate tools. Both tools select
`--workspace --offline --locked` with the same default features and development
profiles. Registry sources and SDK caches are already populated. Igel uses its
normal home-directory CAS, which must be writable. Failed builds retain their
exit status and logs and receive no warm-build score.

Measured on the Apple M5 development machine (arm64, macOS 27.0.1, Rust 1.98.1)
on 2026-10-29, using the development `target/debug/igl` executable:

| Full workspace operation | Cargo + rustc | Igel + urc |
| --- | ---: | ---: |
| Cold check, one run | 10.36 s | 29.29 s |
| Cached check, median of nine | 0.093 s | 0.101 s |
| Cold native build, one run | 36.80 s, passed | Failed at remaining MIR/inference gaps |
| Cached native build, median of three | 0.098 s | Unavailable |

The check compiled all 219 Igel units with zero cached units on the cold run;
its cached repeats compiled zero and reused 219. URC's check does not perform
rustc's full borrow and lifetime analysis, so these timings compare command
latency with different checking guarantees. A failed native build is not a
speed result. Igel/urc is **not yet faster than Cargo/rustc** for this workspace.
One cold run per tool is a snapshot, not a statistically established throughput
comparison. Benchmark runs were sequential with no other build/test jobs running.

Before optimizing BLAKE3 in the development profile, this same comparison had a
cached-check median of **1.666 s** for Igel versus 0.094 s for Cargo. Afterward,
Igel's median was **0.186 s**, approximately **9× faster than its own baseline**.
The embedded compiler is about 161 MB; hashing its contents with an unoptimized
ARM BLAKE3 implementation dominated even no-op builds. Its full content digest
still participates in cache identity, including same-version compiler rebuilds.
`--timings` now includes compiler identity and workspace/toolchain loading so
this startup cost is visible. Cold checking changed only from 29.89 s to 29.43 s;
that small difference should not be treated as a proven throughput improvement.

Raw commands, exit statuses and per-run logs are written below
`.igel/compiler-bench/`. The recorded baseline is `20261029-170055`, the updated
check run is `20261029-170707`, and the native-build run is `20261029-170802`.
The runs after formatting and literal-pattern support were
`20261029-192150` (check) and `20261029-192231` (build). The failed native build
then reported inline assembly in `zmij` and a Vec specialization inference
case in `alloc/src/vec/spec_from_iter.rs`, without a compiler panic. Its 23.96 s
until failure is not a successful compilation time.

On 2026-10-30, after register-barrier, specialization, enum, memory and arithmetic
bring-up, the same sequential runner recorded these new results:

| Full workspace operation | Cargo + rustc | Igel + urc |
| --- | ---: | ---: |
| Cold check, one run | 10.87 s, passed | 30.61 s, passed; 219 compiled |
| Cached check, median of five | 0.096 s | 0.094 s; 219 cached |
| Cold native build, one run | 35.89 s, passed | 24.78 s, failed |
| Cached native build, median of three | 0.100 s | Unavailable |

The check timings compare different guarantees: urc still lacks full borrow
and lifetime checking. The 0.002 s cached median difference is small relative
to run-to-run variation and does not establish a speed lead. At this benchmark
revision, the native build stopped on `alloc::raw_vec::ZERO_CAP` and
`core::num::imp::traits::Float::SIG_BITS` constant evaluation in two crates.
Fail-fast codegen reports one root error per
crate; its time to failure cannot be compared with Cargo's successful build time.
These runs are stored in `20261030-083454` (check) and `20261030-092136` (build).

After that benchmark, further constant evaluation fixes passed `ZERO_CAP`,
`SIG_BITS`, `ALIGNMENT`, `EXP_BIAS`, float `MIN_POSITIVE`, and integer array
tables. A subsequent native workspace attempt stopped at trait-object drop glue
for `Vec<u8>` and evaluation of `Duration::ZERO`, recorded in
`.igel/urc-perf/native-array-tables.log`. Both cases now compile.
At that revision, a separate forced full workspace check passed with 219
units compiled, zero cached, in 32.02 s; this is an Igel-only check, not a new
Cargo comparison. It is logged in `.igel/urc-perf/final-workspace-check.log`.

At that revision, the native regression suite covered 47 programs, including selected exact
comment-only `asm!` barriers, auto-trait removal from trait objects, enum
discriminants, saturating arithmetic, population and zero counts, bulk memory
operations and multiply-with-carry. Further cases cover allocator dispatch,
Box unsizing, explicit struct/tuple and trait-object drops, captureless closure
function pointers, TypeId/Any queries, scalar const functions, integer SIMD
fallbacks, atomic operations and checked 128-bit arithmetic. Both Apple CPU formats cross-link in ABI
tests; this Apple Silicon machine executes only the arm64 programs.

The native compiler also implements overlapping pointer copies through memmove
and volatile loads/stores through 16 bytes. Eleven ABI/runtime tests cover both Apple object
formats, invalid zero-initialization, checked 128-bit failures and a four-thread
counter using compare-exchange and fetch-add. The Igel integration test exercises
128-bit division and Duration arithmetic through embedded hyprlnk. Automatic
scope cleanup, additional drop-glue shapes and portions of the bundled OS layer
remain incomplete; passing these regressions does not establish a full native
workspace build or a speed advantage over Cargo/rustc.

On 2026-10-31, native constant allocations gained symbolic data/function pointer
relocations, generic aggregate const calls, field projections and receiver
borrows. `igel_bench::tool::SCRUB`, Crossbeam's `Deferred::NO_OP`, its asserted
buffer layout and iterator `MERGE_BY` constants now evaluate. Successful constant
images and emitted symbols are cached per concrete definition/arguments/type;
small scalars remain immediate values. Static initializers participate in
function collection, and emission consumes allocations without cloning the pool.
Additional native regressions cover closure capture drops, AssertUnwindSafe calls,
8–128 bit reversal, dynamic value layouts, SIMD splat and mask reductions.

Further development added bounded MIR constant execution for loops, mutation,
returns, enum values and immutable static reads. Inline const expressions are
cached and remain compile-time operations, including discarded unit values and
diverging expressions. SIMD shuffles validate constant indices and combine
consecutive lanes into bulk copies; lane extraction/insertion handles constant
and dynamic indices. Specialization proofs solve associated-type equalities
before checking bounds on inferred parameters, fixing tuple unzip for both
trusted and untrusted iterator lengths. Signed negative literals are folded,
including signed minima that previously tripped runtime overflow checks.

Interpreter allocations use indexed lookup and preserve local pointer aliases.
Only allocations reachable from generated code or static initializers reach the
object. A const-loop fixture snapshot reduced its Mach-O `__data` section from
496 to 408 bytes, with unchanged text-section size. The section counts and object
hashes are recorded in `.igel/urc-perf/constant-allocation-size.json`; this measures
emitted data size only.

At that revision, `igl b --compiler urc` reached unsupported const-MIR
`OffsetOf` in `igel-bench` and `simd_shr` in `hyprlnk`. That failure is
logged in `.igel/urc-perf/workspace-const-mir-progress.log`.

A forced `igl check --workspace --compiler urc --offline --locked --rebuild-all`
passed with **219 compiled, zero cached, 66.76 seconds**, logged in
`.igel/urc-perf/workspace-check-const-mir.log`. This is slower than the
earlier 32.02-second run and is not a new controlled Cargo comparison. The
compiler's 41 compilation regressions, 47 native run-pass programs and eleven
ABI/runtime tests pass. Native full-workspace build performance remains
unmeasured because that build still fails.

The 2026-10-29 cached-check median was **0.101 s**, down from 0.186 s (about **46% less
wall time**). The full executable digest is now retained while its Unix device,
inode, size, nanosecond mtime and nanosecond ctime are unchanged. Restoring mtime
after an in-place write does not preserve ctime; replacing the file changes its
identity. Filesystems/platforms without a precise change time rehash instead.
Tests cover same-size writes with restored mtime, file replacement and damaged
cache data. Cold checking remains roughly unchanged from the previous 29.43 s;
the new checks also validate formatting trait bounds and dynamic count types.

Native work in this round adds real stdout/stderr formatting, borrowed trait
objects and struct-tail unsizing, string and byte-string literal patterns,
byte-table static relocations and runtime core intrinsics. Monomorphization
solves nested projection constraints before specializing method bodies and caches
successful closed resolutions. Late-requested functions retain their referenced
statics. Symbol identities include complete semantic generic arguments: debug
names omit closure captures and previously gave different iterator shims the same
symbol. Native regression programs exercise both specializations in one binary.
The suite also caught and fixed an intrinsic result-width stack overwrite and an
ARM signed-multiply overflow encoding error. Formatting, literal matching and
bit/overflow golden outputs were checked against rustc; the Igel two-package
integration now prints through urc's formatter.

The Apple native backend also links C-compatible dynamic libraries on arm64 and
x86_64, gives them the `.dylib` output name, and honors explicitly requested
static archives even when a dylib with the same name exists. C ABI coverage
includes mixed float/integer aggregates and packed, unaligned aggregates;
x86_64 classification recursively merges the actual field layouts. Both CPU
variants are cross-linked in tests. Only arm64 programs execute on this machine,
which has no Intel execution support installed.

## Compiler speed follow-up (2026-11-01)

The latest isolated, sequential, offline/locked comparison used fresh output
directories and a writable normal CAS. No other builds or tests ran alongside
it. All commands succeeded:

| Workspace check | Cargo + rustc | Igel + urc |
| --- | ---: | ---: |
| Cold | 22.730 s | 55.226 s |
| Cached median (three alternating repetitions) | 0.184 s | 0.164 s |

Igel compiled all 219 units with zero cached in the cold run; all 219 were
cached on each repeat. Compared with the earlier 63.215-second snapshot below,
the cold Igel command used about 13% less wall time. It remains about 2.43 times
slower than Cargo on cold checks. The checks still have different guarantees:
urc does not implement rustc's full borrow and lifetime checking. Native
self-build failures still prevent a successful full-build comparison.

Commands, tool versions and individual runs are recorded in
`.igel/compiler-bench/20261101-013023/results.json`. An intermediate snapshot
measured 58.795 s cold and 0.166 s cached, recorded in
`.igel/compiler-bench/20261101-012311/`.

The same recorded `hyper-util` invocation, using one compiler thread and three
successful repetitions per snapshot, improved from a 3.140-second median to
2.271 seconds (about 28% less time). These replay results are in
`.igel/urc-perf/speed-baseline-current/` and `speed-discovery-final/`.

The implementation changes address measured frontend work:

- Interned argument/type lists probe borrowed slices before allocating, cache
  structural flags, and allocate transformed lists only when an element changes.
- Method probes reject incompatible receiver shapes/arity before creating
  speculative variables and instantiate each method's generic parameters once.
  Inherited parameter lists are cached per definition.
- Each body retains independently proved auto-trait answers and concrete,
  obligation-free associated-type results between solver calls. Ambiguous
  answers, inference effects and coinductive dependencies stay local.
- Igel opts target libraries into early source-interface publication. The complete
  interface is written atomically before validation so consumers can overlap their
  work. Producers still run every check; failures remove provisional outputs and
  fail the workspace. Exact companion metadata remains authoritative before its
  archive exists, including renamed/versioned dependencies, cfgs and editions.
- Previously checked dependency interfaces and sysroot sources avoid constructing
  ordinary function-body ASTs only when those bodies have no macros, attributes or
  nested items. Const, async, opaque-return and const-impl bodies remain available;
  root crates and native binary/object invocations retain full parsing.
- Import resolution keeps a pending worklist. Failed filesystem crate searches
  are cached within one invocation; new extern bindings remain visible. Explicit
  Dependency directory entries are reused until the directory changes. Explicit
  sysroots stop searches from falling through to unrelated installed toolchains.
- Module prefetch reuses the compiler's existing pool with 64 MiB parser stacks.
  Direct resolver callers retain the separate-stack fallback. Scheduler commands
  defensively assign one urc thread when no extra threads are assigned; the
  ordinary scheduler path already supplied that budget before this change.
- Expanded AST/resolver data is released after HIR construction. Compiler and
  hot dependency development profiles now use optimization level 3 while
  retaining debug information. This increases the cost of rebuilding the tool
  itself, and avoids comparing a lightly optimized compiler against release rustc.

Regression coverage includes concurrent borrowed-key interning, inference
rollback, later macro-generated imports, authoritative sysroot selection, and
actual compiler subprocess budgets of one and four threads under an inherited
17-thread environment. Interface tests cover failed producer cleanup, repeated
workspace failure followed by repair, byte stability, exact absent-archive
companions, and const/async/opaque/nested-impl/exported-macro semantics. These improvements do not establish a large overall win
over Cargo/rustc; dependency source loading remains an architectural cost.

An isolated four-job experiment (`--jobs 4 --warm-runs 0`) took 65.503 s with
Igel/urc and 29.812 s with Cargo/rustc. Both succeeded, and Igel compiled all
219 units with zero cached. Lowering concurrency was slower on this machine,
so the default job policy was retained. Results are in
`.igel/compiler-bench/20261101-013839/results.json`.

Final validation passed all 43 compilation regressions, 66 native programs,
eleven ABI/runtime tests, native dependency linking, host procedural macros,
six channel tests, stdin, instruction encodings and four inference/interner
unit tests. All 35 scheduler tests and both embedded Igel integration tests
passed. Native macOS programs execute on arm64 here; Intel output cross-links.

## URC follow-up measurements (2026-11-01)

The reproducible comparison script is `bench/compare_compilers.py`. On this
Apple M5/macOS 27.2 machine, a sequential offline, locked workspace-check run
with a writable normal CAS measured:

| Check | Cargo + rustc | Igel + urc |
| --- | ---: | ---: |
| Cold output directories | 21.635 s | 63.215 s |
| Cached median (three alternating repetitions) | 0.198 s | 0.173 s |

All commands succeeded. The Igel cold command compiled 219 units with zero
cached; each repeat reused all 219. These are whole-command wall times.
Results, commands, versions and logs are in
`.igel/compiler-bench/20261101-000627/`. The sandbox-only trial immediately
before it could not write the home CAS, so its repeated uncached compilations
are excluded from the cached comparison. No other builds/tests ran during the
writable-cache measurement. URC does not perform rustc's full borrow/lifetime
checks, so the checks provide different guarantees. Cold checking remains
roughly 2.92 times slower; the small cached advantage is not a full-build win.

Backend work reuses statement/terminator scratch slots, copies aggregates in
sixteen-byte chunks, uses ARM immediate addressing, and emits NEON integer
shifts where the vector shape permits. One frozen SIMD-shift fixture, compiled
with the same crate name and one Rayon thread, measured:

| Static metric | Baseline | Scratch reuse, bulk copies, immediate addresses |
| --- | ---: | ---: |
| Mach-O text bytes | 204,224 | 163,936 |
| Object bytes | 262,925 | 222,637 |
| Sum of declared function frame bytes (456 functions) | 96,944 | 66,640 |
| Largest declared frame | 2,368 | 1,456 |

The recorded snapshot precedes subsequent drop-glue additions. Object hashes
and stage measurements are in `.igel/urc-perf/arm-address-code-size.json`.
The fixture executed correctly. Text decreased about 20% and summed declared
frame space about 31%; the latter does not measure peak memory or maximum call
stack depth. Individual codegen timings did not establish a compile-time win.
A three-run, single-thread `hyper-util` replay likewise changed its median
from 3.147 to 3.101 seconds after scalar-constant caching, too small to claim
a substantial improvement.

Compatibility work now covers target-aware const offsets/array lengths,
imported trait constants, bounded mutable const tables, float remainder/math,
SIMD arithmetic/casts/shifts, integer rotations/swaps, generic pattern ABI
handling, const-impl methods and TypeId equality. Explicit drop glue supports
arrays, slices, slice tails, trait objects and direct/niche enum variants.
Automatic scope cleanup, borrowing/lifetime checks, coroutines, general inline
assembly and runtime gaps still prevent claiming support for most Rust or a
working native Igel self-build. Native full-workspace performance cannot be
compared until that build succeeds.

After additional ARM SHA-256/pairwise-reduction lowering and propagation of
native archive/framework flags through dependency metadata, `igel-bench` and
`hyprlnk` compile and link. The exact `igl b --compiler urc` command still
fails on the final `igl` crate: alloc's string-joining path reports `len` on an
unresolved `&_` receiver. See
`.igel/urc-perf/workspace-native-dependencies-progress.log`. A smoke test of
the compiled `igel-bench --help` traps while rendering an anstyle color;
`.igel/urc-perf/igel-bench-native-help.log` records its signal exit. These
artifacts are not yet usable replacements for their rustc-built counterparts.

A fresh forced workspace check passed all 219 units with zero cached in
78.03 seconds; see `.igel/urc-perf/workspace-check-native-dependencies.log`.
It overlapped compiler regression tests, so it verifies correctness without
replacing the sequential benchmark above.

The final compiler suite passed 41 compilation regressions, all 66 native
run-pass programs, eleven ABI/runtime tests, the transitive native-dependency
test, six channel tests, host procedural macros, stdin and instruction-encoding
checks. Both Apple architectures cross-link; only arm64 executes on this host.
The embedded Igel two-package native-build integration also passed in 4.03 s.

## Shared urc workspace checking (2026-11-01)

`igl check --compiler urc` now checks compatible workspace graphs in a shared
compiler context. Previously, each crate reconstructed much of the same
source-backed dependency graph. Interface publication remains provisional:
every requested crate's bodies are checked before its artifacts enter the CAS.
Host build scripts, procedural macros and their host dependencies still use
rustc. Native builds keep the native compiler path.

Each source retains its producer's edition, cfgs, environment, working directory
and exact dependency aliases. Immutable interface snapshots isolate concurrent
builds; failed checks discard provisional outputs. Cache restores relocate exact
hashed artifact names and use the current graph's sources, rather than old
output directories. Graphs with repeated source roots, mixed targets or
unsupported wrappers use per-crate checking; `IGEL_URC_BATCH=0` selects that
path explicitly. URC's incomplete dep-info is not treated as a full source
read set: local units retain package-wide source fingerprints.

Type and argument interning now keeps a small per-thread cache, retaining full
equality checks and unique interner identities. Symbol interning likewise avoids
shared locks for recent names. Parser identifier checks consult source editions
only for edition-sensitive words; forwarded lookahead tokens use their own
source edition. Trait lookup for a rigid generic parameter considers blanket
and unresolved impl headers, rather than instantiating concrete impls that
cannot unify with that parameter. Native inference also excludes downstream
impls from dependency bodies.

A standalone shared-workspace replay reduced its type-checking phase from about
9.3 seconds to 2.9 seconds; parse/expand/resolve fell from about 5.7 to 4.5
seconds. These phase measurements exclude host builds and publication and are
not whole-command comparisons. Running early and final checker waves, splitting
checks across processes, and scheduling larger bodies first did not show useful
improvements; those scheduling changes are not enabled.

The final sequential comparisons used three fresh target directories per tool,
alternating cold-run order, followed by five alternating cached repeats. No
other build/test jobs ran alongside them. All commands passed; each cold Igel
check compiled all 219 units with zero cached, and each repeat reused all 219.
Whole-command median wall times on the M5/macOS 27.2 machine were:

| Executable / check | Cargo + rustc | Igel + urc |
| --- | ---: | ---: |
| Release executable, cold median of three | 22.363 s | 20.336 s |
| Release executable, cached median of five | 0.185 s | 0.146 s |
| Development executable, cold median of three | 22.301 s | 21.795 s |
| Development executable, cached median of five | 0.186 s | 0.156 s |

The release experiment is `.igel/compiler-bench/20261101-134802/`. The final
development experiment is `20261101-135553`; its orchestrator, TOML parsing and
cache libraries now also compile with optimization in the development profile.
The release experiment preceded those development-only profile changes.
Neither final experiment set `IGEL_URC_BATCH`: shared checking is the default.
Each Igel cold trial was faster than every Cargo cold trial within the same
experiment. The development cold median advantage is only about 2.3%, so this
is a modest lead on this workspace/device, not evidence of broad dominance.
The first cached repeats took 0.383 s (release) and 0.333 s (development), and
remain included in the reported medians.

Reproduce the final development comparison with:

```sh
cargo build -p igel-cli --offline
python3 bench/compare_compilers.py --mode check --cold-runs 3 --warm-runs 5
```

Add `--igl target/release/igl` after building that executable to compare the
release compiler, or `--urc-batch off` to select per-crate checks. The runner
records commands, versions, exit statuses and every individual timing.

Before the final generic-impl pruning, the batched release check took 25.690 s
versus Cargo's 22.598 s (`20261101-132557`). The earlier unbatched release check
took 46.523 s (`20261101-020925`), and the initial development baseline took
63.215 s (`20261101-000627`). The final development median is approximately
three times faster than that initial snapshot; these baseline snapshots were
single cold runs rather than repeated medians.

Validation passed 48 compiler regressions, all 66 native run-pass programs,
eleven native ABI/runtime tests, three native dependency/runtime tests, the
shared-workspace context test, six Igel integration tests and 35 scheduler
tests. Parser/span tests include mixed-edition macro lookahead and the active
toolchain's standard-library source corpus. The native ABI suite cross-links
both Apple architectures; arm64 binaries execute on this host.

Full borrowing/lifetime checks remain absent. Native Igel self-compilation still
stops at unsupported coroutine MIR in reqwest, after the alloc inference issue
was resolved; successful checking does not establish a working native self-build.

## Advanced Compiler Acceleration: `rustc-runified`

In standard Rust compilation, executables must wait for every upstream library rlib to be fully generated before compilation begins.

With [rustc-runified](../rustc-runified/README.md) installed (`build.compiler = "auto"`), Igel unlocks two major architectural improvements:

### Pipelined Binary Linking

Executables, test runners, and benchmarks compile against dependency metadata immediately — just like libraries. When dependencies finish generating code, the executable only performs a fast final link. 

On Igel's own clean build, compiling the final binary overlaps with code generation of its largest dependencies, shaving overall build time from **55.4 seconds down to 47.1 seconds**.

### Deterministic Parallel Frontends

On stable toolchains, setting `build.frontend-threads = "auto"` allows crates starting during idle CPU windows (such as end-of-chain crates) to activate multi-threaded frontends with guaranteed deterministic output matching single-threaded builds.

## Demand-driven hyprlift native compilation (2026-11-04)

The independent compiler now emits requested native instances through an initial hyprlift optimization tier. The [native measurements](../urc/docs/hyprlift-performance.md) retain raw before/after samples, separate objects from linked executables, and validate program output at O0/O2. Total compile times remain broadly similar: dependency frontend costs dominate the std-using fixtures. These measurements do not establish the requested seconds-long complete workspace builds or millisecond compilation for arbitrary crates.

## Shared native urc compilation (2026-11-04)

Compatible native builds now share expansion, resolution and type checking across
target producers, loading std/dependency source once and emitting requested
executables and native libraries from that context. This removes the repeated
frontend work that dominated the earlier standalone measurements. Outputs remain
staged until all checks and links succeed; host build scripts/procedural macros
continue through the host toolchain.

| Generated native workload | Previous Igel/urc | New Igel/urc | Cargo/rustc |
|---|---:|---:|---:|
| 42 packages, debug, fresh targets | 6.541 s | 0.778 s | 0.932 s |
| 202 packages, debug, fresh targets | 25.785 s | 1.988 s | 4.364 s |
| 42 packages, release, fresh targets | 6.560 s | 0.788 s | 0.939 s |
| 202 packages, debug, cached | 0.137 s | 0.151 s | 0.367 s |

These are medians of three cold or five cached samples on this arm64 macOS
development machine. Each workspace contains small std-using libraries arranged
in four chains and two binaries; both binaries passed runtime checks after every
sample. Fresh targets retain warm source/SDK/filesystem caches; Igel cold runs
disable artifact restoration. Cargo numbers come from the candidate experiments.
The 202-package cold build is 13.0× faster than previous urc and 2.2× faster
than Cargo/rustc on this workload. Cached builds have not improved against
previous urc; the small cached release workload is slightly slower than Cargo.

The [full report](../urc/docs/native-workspace-performance.md) retains all raw
samples, logs, commands, binary hashes, validation and reproduction instructions.
This synthetic workload does not establish a working native Igel self-build,
arbitrary-crate millisecond compilation, full ownership/lifetime checking, or
release runtime optimization parity.
