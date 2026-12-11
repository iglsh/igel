# URC rename and compatibility validation — 2026-12-10

URC means **Ultra Rust Compiler**. The compiler source directory is `urc/`,
its executable and Rust library are `urc`, and frontend/backend packages use
`urc-*`. Igel selects it with `--compiler urc` or `--experimental-urc`.
The embedded dispatch variable is `IGEL_URC`; an executable override uses `URC`.
A prepared upstream standard library is selected with `IGEL_URC_SYSROOT`.
Compiler debugging variables and custom flags now use `URC_` and `--urc-*`.

Source interface magic is now `URC_META`. Rebuild old compiler artifacts and
prepare a fresh source sysroot; old HYPRC interfaces are incompatible.
The batch reader derives its header buffer size from the marker itself.
The upstream Git transport URL remains the existing repository URL.
Hyprcross, Hyprlnk and Hyprlift keep their existing project names.

## Reproduction on macOS arm64

```sh
cargo test --manifest-path urc/Cargo.toml --workspace --all-targets
cargo test -p igel-common --lib
cargo test -p igel-registry --lib
cargo test -p igel-cli --test urc_native
python3 urc/tools/prepare_upstream_std.py --urc urc/target/debug/urc --output /tmp/urc-std --offline
python3 urc/tools/upstream_std_smoke.py --urc urc/target/debug/urc --sysroot /tmp/urc-std --report /tmp/urc-std-results.json
python3 urc/tools/upstream_igel_smoke.py --igl target/debug/igl --urc urc/target/debug/urc --sysroot /tmp/urc-std --report /tmp/urc-igel-results.json
python3 urc/tools/network_smoke.py --igl target/debug/igl --urc urc/target/debug/urc --sysroot /tmp/urc-std --offline --report /tmp/urc-http-results.json
python3 urc/tools/release_smoke.py --igl target/debug/igl --report /tmp/urc-release-results.json
```

The sysroot output directory must be new or empty. The fixture dependencies
must already be cached for offline operation.

Verified checks:

- Compiler workspace/all-targets with the execution corpus run separately:
  165 test functions passed. The 54 compile regressions passed again after
  bounding the work done by each trait proof.

- Native execution corpus: the December 11 O0 and O2 suites passed. The closure
  and nested associated-bound fixtures added later passed individually at both
  optimization levels.

- Igel native integration: 21 tests passed.
- Common library: 91 tests passed.
- Registry library: 18 tests passed.
- Igel release smoke: 11 checks passed, including check/build/run/test.
- Fresh upstream source sysroot: core, alloc, std and pinned dependencies checked.
- Upstream std matrix: 40 build variants passed, covering Rust 2021/2024 and O0/O2,
  with execution checks for collections, processes, threads, networking and floats.
- Upstream std through Igel: 12 checks passed, including host tools and source
  interface invalidation with batching enabled and disabled.
- Locked ureq HTTP workload: six rustc/URC build-and-execute variants passed.

The common-library run exposed a Darwin SIGPIPE termination when writing to an
exited child. Child stdin writes now set Darwin's F_SETNOSIGPIPE on the pipe;
credential-provider writes use that path. The broken-pipe regression now passes.
Other platforms retain the existing signal-mask implementation.

These are bounded compatibility checks, not proof of complete Rust support.
Full borrow/lifetime checking, unwinding, full upstream standard-library
conformance, broad ecosystem testing and platform release gates remain open.
See [the compiler roadmap](../urc/ROADMAP.md).

## Native compiler-host gate

A fresh `igl build -p igel-cli --bin igl --compiler urc --offline
--target-dir /tmp/urc-native-selfhost-20261210` compiled 218 units with no cache
hits in 30.74 seconds. This proves a native Igel executable can be produced;
host build scripts and procedural macros still use rustc.

The generated executable passes version, help, project discovery, metadata and
tree, plus the no-core direct compiler and generated-program probes (7/11
checks passed). Its std-based compiler-host check/build/run/test probes each exceeded a
120-second deadline. Sampling the check compiler showed active standard-library
definition collection. The rustc-built Igel host passed all eleven checks.

On December 11, URC checked and built the 218-unit Igel CLI against upstream
`std`. The build used aborting panics and the resulting native Igel passed all
eleven smoke checks. Its embedded compiler checked and built a two-package
project, ran its binary, and ran its tests. The default unwind configuration
still fails to emit upstream `std`'s `catch_unwind` intrinsic.

The compiler's internal Fx collections now use the same hash-table library as
its interners. A host built against bundled `std` completed the two-package
check and build after this change. Its run probe exposed the stub for
`CommandExt::exec`. The implementation now replaces the process on Unix and
shares argument, environment, stream, and hook setup with spawn. The process
regression compares successful replacement and failure handling against rustc.
The rebuilt bundled-library host ran the two-package program and passed its
unit test in separate probes. The successful test retry used one build job.

```sh
CARGO_PROFILE_DEV_PANIC=abort IGEL_URC_SYSROOT=/tmp/urc-std \
  URC="$PWD/urc/target/debug/urc" target/debug/igl \
  build -p igel-cli --bin igl --compiler urc --offline --target-dir /tmp/urc-native-host
RAYON_NUM_THREADS=3 python3 urc/tools/release_smoke.py \
  --igl /tmp/urc-native-host/debug/igl --timeout 120 --report /tmp/urc-native-host.json
```

## Local project corpus

On macOS arm64, Igel's URC backend built and ran AnyMon, Hit and Keylaut from
local working copies. AnyMon passed 118 tests across eight test binaries,
including a ZIP round trip and subprocess lifecycle tests. Hit passed 12 tests
and Keylaut passed 33. Native release binaries for all three passed command-line
smoke tests. Hyprcross, Hyprlnk and the Tokio example built with URC. The Tokio
example printed `Hello world!`. A separate native smoke program computed the
expected SHA-256 digest using `sha2` 0.11.1, and Igel checked an isolated
`rkyv` 0.8.18 dependency graph.

The Axum video/PDF server built all 96 units from scratch. Its native binary
served static HTML and returned HTTP 400 for an invalid conversion request
and HTTP 404 for an unknown job on localhost. It converted a synthetic local
HLS video, reported completion through server-sent events, and served a
four-frame PDF with a correct cross-reference offset.

`zz` built 208 units in both dev and release profiles using URC, passed five
tests, and ran its CLI successfully.
`zz init -y` wrote a valid package manifest in a temporary directory.
Igel also checked isolated dependency graphs for `rand_core` 0.6.4,
`digest` 0.10.7, and `crypto-bigint` 0.5.5.

The local-project builds exposed compiler failures in associated type
resolution, recursive constants, async cleanup, receiver-bound method
selection and macro expansion. They also exposed standard-library gaps
in buffered output and cursor seeking. The executable fixtures cover those
regressions, along with scoped cleanup and pinned lifetimes in async
functions, integer SIMD reductions and saturating arithmetic, and AArch64
SHA-512 instructions.

Igel also kept Devyy's vendored `glib` patch in the desktop and installer
dependency graphs. Relative `include_str!` calls emitted by host procedural
macros now resolve from the calling source file. Hit Desktop reached
Objective-C binding type checking after that fix. The complete desktop builds
and Devyy server still have unresolved compiler diagnostics. The isolated
`p256` 0.13.2 graph now builds and runs in dev and release, and passed a cold
per-crate build with batching disabled. A native program
derived the expected compressed P-256 public key from a fixed test scalar.
This exercised associated-type equality propagation through supertraits,
generic trait arguments supplied by the caller, and volatile aggregate stores.
The volatile intrinsic fixture also verifies reads and writes of odd-sized and
large values, including the bytes adjacent to an unaligned byte array.

The Devyy installer also exposed lost Rust library metadata in a package that
emits `rlib`, `cdylib`, and `staticlib` artifacts together. Its package binary
now resolves its library. The Igel regression verifies all three artifacts and
executes the dependent binary in cold and warm builds, with batching enabled
and disabled. The installer still has type-checking errors in dependencies.
Fixed-length array destructuring now supplies the length during `try_into()`
inference, which resolves a failure in the `moxcms` dependency.
With parsing and formatting enabled, `time` 0.3.55 now passes its isolated
dependency check. Native ISO-8601 execution still needs evaluation of generic
associated constant function calls in range bounds.
The host macro bridge accepts invisible token groups around trait declarations
and implementation methods, including separate groups for their attributes.
The bundled `HashSet::replace` returns the old value when replacing an equal
entry, as needed by `cookie`'s jar implementation. The bundled
`std::io::read_to_string` uses the caller's reader and propagates I/O and UTF-8
errors.

`image-webp` 0.2.4 encoded two pixels and decoded them through a buffered
reader with an exact pixel match. The bundled library now supports relative
seek, buffered reader positions, buffered writer seek, and ASCII case
conversion for OS strings. The `objc2` 0.6.5 dependency check went from 136
diagnostics to three by distinguishing the C and C-unwind function pointer
types. The three diagnostics concern const evaluation of Objective-C selectors.

The early const evaluator now carries string and byte-string arguments through
const function calls. Array-length trait checks cover byte length, indexing,
ASCII classification, and string-to-byte conversion. The isolated `objc2`
check still reports three selector errors. Its selector classification also
uses loops with mutation and slice destructuring.

On a local working copy, `rpath` passed 15 tests across four native binaries.
It needed `HashSet::intersection` and the comment-only two-register barrier
used by `zmij`. The latter preserves both register inputs through MIR
optimization. The standalone `rpath` release CLI also built and reported its
version after URC gained the ARM64 DIT, barrier and NEON assembly forms used by
`constant_time_eq`. A separate executable checked equal inputs and every
single-byte mismatch at lengths through 98 bytes with `constant_time_eq`
0.6.1. The native fixtures exercise DIT state restoration and vector results
at O0 and O2. The three-package `derkernel` workspace passed metadata
checking for its configured target. Native emission for
`x86_64-unknown-none` is still unsupported.

Igel can reproduce the AnyMon test run from a copy of the project after the
lockfile's dependencies are cached. Use absolute paths to the built tools.

```sh
URC=/path/to/rune/urc/target/debug/urc /path/to/rune/target/debug/igl \
  test --compiler urc --offline --target-dir /tmp/urc-anymon-test
```
