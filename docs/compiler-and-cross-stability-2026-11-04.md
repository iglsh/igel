# URC tests and large cross-build stability — 2026-11-04

Validation host: arm64 macOS. Commands use the rustc-built `target/debug/igl`
with embedded urc and hyprlnk, from the Igel workspace root. Local command
outputs are in `.igel/stability-tests/` (ignored).

## Native tests

`--test` previously retained test functions but generated no test entry point;
Igel failed to link with undefined `_main`. The resolver now discovers tests
following item macro expansion and creates an entry point for each checked test
producer. Dependency crates keep their own cfg contexts: a test consumer cannot
enable tests inside normal dependencies. Private nested modules, raw identifiers,
qualified standard test attributes, ignored tests, `Result` returns and
`#[should_panic(expected = "...")]` have executable regression coverage.

The bundled Unix std runner executes tests in isolated child processes, captures
output and records Rust panics through a private pipe. A crash or error return
cannot satisfy `should_panic`. Failed suites exit 101. Listing, exact/substring
filters, skipped/ignored tests, nocapture and positive thread limits work with
Igel's existing reporter, batching and failed-test selection. Execution within
each runner is sequential; separate Igel test binaries may still run concurrently.
This is process isolation, not Rust stack unwinding: panic-time destructors and
`catch_unwind` are not implemented by the harness. Native `#[bench]` execution is
rejected explicitly.

Rustdoc uses rustc and rejects urc metadata. When doctests exist, the planner
builds a separate rustc dependency closure and passes those artifacts to rustdoc.
Host tools remain shared; unit and integration executables still use urc.
Build scripts receive the compiler path and cfg of their consuming unit: real
rustc for host/doctest copies, or the embedded dispatch marker for urc targets.
Version probes in all three contexts have integration coverage; the forced root
rebuild also exercises libc's version probe.
`--no-doc` and target-specific selection avoid this additional compilation.

Running the actual `igel-common` suite exposed empty bundled std path iterators.
`Path::components` and `iter` now normalize Unix separators and dot components,
retain parent components, report remaining paths, and support iteration from
both ends. `File::options` and `JoinHandle::is_finished` also have native behavior.

## Artifact isolation

Artifact names now distinguish compiler backend, effective profile, flags,
linker/environment settings and the recursively configured dependency graph.
This prevents rustc from reading urc metadata and prevents consumers of one
proc-macro2 feature variant from finding a syn compiled against another variant.
A regression alternates and concurrently builds rustc/urc consumers with
transitively different features, then executes their outputs.

Native tool identities include target-specific CC/AR/RANLIB, flags and related
build-tool environment settings even when a build script does not declare them
with `rerun-if-env-changed`. Changing the target archiver therefore invalidates
stale native archives. The selected urc's bundled library source contents are
also fingerprinted so editing std invalidates cached executables/test successes.
The artifact naming migration causes one initial cache miss; existing cache
contents are preserved.

## Hyprcross

The real Igel CLI cross-build initially failed on ring and zstd symbols. C source
compilation produced valid ELF objects, but macOS ar/ranlib silently discarded
those members and produced 96-byte empty archives. Hyprcross now finds LLVM
archive tools in PATH, the active Rust toolchain or common LLVM installations.
When llvm-ranlib is absent, an immutable cached adapter invokes `llvm-ar s`.
Explicit native tools remain respected. A regression archives an AArch64 ELF
object and verifies that both its member and exported symbol survive indexing.

SDK paths and existing Rust flags are passed with Cargo's encoded flag format;
C/C++ SDK flags preserve target overrides and quote SDK paths. The standalone
hyprcross copy of hyprlnk also receives the Mach-O chained-fixup/TLS corrections
already present in Igel's linker, including its zero-fill regression.

## Reproduce

```sh
cargo build -p igel-cli --bin igl
target/debug/igl test -p igel-common --lib --compiler urc --no-doc --rebuild-all
cargo test -p igel-cli --test urc_native
cargo test -p igel-common -p igel-scheduler -p igel-compiler --lib
cargo test --manifest-path urc/Cargo.toml \
  --test compile --test native_abi --test run_pass --test test_harness
cargo test --manifest-path hyprcross/Cargo.toml
cargo test --manifest-path hyprcross/Cargo.toml -p hyprlnk --test macho \
  chained_fixup_pages_do_not_map_file_bytes_over_zero_fill

target/debug/igl cross build -t aarch64-unknown-linux-gnu \
  --builder igl -p igel-cli --bin igl
hyprcross/target/debug/hyprcross build -t aarch64-unknown-linux-gnu \
  --builder cargo -p igel-cli --bin igl
```

A successful cross link does not establish execution on Linux. This host has no
AArch64 Linux emulator, so foreign outputs are inspected, not executed. This
work does not guarantee arbitrary crates or targets. The earlier observed
native Igel self-hosting process-hook/heap defects and incomplete Rust safety
checks remain documented in
[the runtime report](../urc/docs/native-runtime-and-progress-2026-11-04.md).

## Recorded validation and performance

Passed on this host:

- The real `igel-common` suite under urc: **91 passed** (forced rebuild).
- Twelve Igel native integration tests, including default doctests, integration
  tests, build-script environment, ignored tests, failing tests, `--failed`,
  mixed backends and concurrent transitive feature variants.
- 53 compiler regressions, eleven native ABI tests, four sysroot tests and two
  native test-harness tests.
- 91 common, 39 scheduler and nine compiler-invoker unit tests under rustc.
- Hyprcross: 35 library, nine CLI and five target tests; the nested linker’s
  chained-fixup/zero-fill regression.
- Actual Igel CLI AArch64 Linux builds with both builders. Igel rebuilt **215
  units, zero cache hits**; a repeat reused all 215 units and reported **0.13 s**.
  The forced cross validation ran alongside other checks (241.08 s reported),
  so it is not a compiler speed comparison. The Cargo path also linked the
  complete CLI successfully. Both outputs were inspected as AArch64 ELF PIEs,
  with `/lib/ld-linux-aarch64.so.1` as interpreter and libc/libm/libgcc_s imports.

All **87 native run-pass programs** also compile, execute and match their
expected output at both O0 and O2 (174 compile/execute checks), including forward,
reverse and mixed-direction path iteration. These passed alongside the focused
harness and ABI tests.

The six generated `igl`, `hyprlnk` and `igel-bench` help/version checks also
passed. These are startup smoke checks, not a native Igel self-hosting claim.

End-to-end measurements with no other builds/tests launched by this session:

| Root command | Compiled | Cached | Wall time |
| --- | ---: | ---: | ---: |
| `b --compiler urc --rebuild-all --timings` | 220 | 0 | 41.833 s |
| Immediate unchanged builds, three samples | 0 | 220 | 0.120–0.134 s |
| `check --compiler urc --rebuild-all --timings` | 220 | 0 | 21.077 s |
| First check after the forced check | 122 | 98 | 8.899 s |
| Later unchanged check 1 | 0 | 220 | 0.164 s |
| Later unchanged check 2 | 0 | 220 | 0.121 s |
| Final unchanged build | 0 | 220 | 0.119 s |

An intervening diagnostic timed check rebuilt all 220 units (21.18 s reported
by Igel); subsequent timed and plain checks restored all 220. A build after the report edit also rebuilt 207 units (13 cached, 39.18 s
reported); later check/build switching restored all 220 units again. These
intermittent cache invalidations remain unexplained, so the measurements do not
establish that every repeat immediately reaches the warm path. The raw
samples are retained instead of labeling those rebuilds as cache-hit timings.

The earlier runtime snapshot rebuilt the same 220 units in 43.089 s and checked
them in 21.210 s. This is consistent with retaining the previous build speed,
not evidence of a statistically established speedup or a new Cargo comparison.
Source/SDK/OS caches were warm; forced runs disable artifact restoration.

Commands, wall times, exit codes, counts and compiler executable SHA-256 are in
`.igel/stability-tests/performance-final.json`. Other logs include
`igel-urc-integration-backend-final.log`, `urc-common-suite-final.log`,
`urc-regressions.log`, `harness-and-sysroot-final.log`,
`hyprcross-igel-linux-final.log`, `hyprcross-cargo-igel-linux.log`, and
`native-output-smoke-final.json`. The earlier failed forced-build sample is
preserved as `performance-host-probe-failure.json`; the backend/version-probe
regression it exposed is fixed and covered by the integration tests.
