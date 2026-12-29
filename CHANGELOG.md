# Changelog

All notable changes to Igel are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

Igel uses `YEAR.MINOR.PATCH` for stable versions. Release candidates append
`-rc.N` and can be selected explicitly in the installer.

## [Unreleased]

## [2027.1.0-rc.4] - 2026-12-29

Igel formats and lints Rust itself now, and its compiler URC has grown from a compiler for
selected programs into one that compiles the sources of rustc and Bun and the 280 most used
crates without errors. rustc remains the default compiler; URC is still experimental (`--compiler urc`).

### Added

#### Formatter

- `igl fmt` formats Rust itself: in rustfmt's default style, for all editions, without rustfmt
  being installed. It follows rustfmt's own tests and the stable options of `rustfmt.toml`
  and `.rustfmt.toml`, `#[rustfmt::skip]` included. Options that need a nightly rustfmt are
  ignored with a warning.
- It takes files with their modules (`igl fmt src/lib.rs`) and stdin (`-`, with
  `--stdin-filepath` for editors), and `--edition`. `--check` shows a diff.
- Code and comments are compared with the original before a file is written. An item whose layout
  would lose something stays as it is, with a warning that names its line. A file that can't be
  parsed is reported and left alone.
- It repeats a layout until it is stable, and keeps `\r\n` line endings.
- It formats files in parallel and is 16 to 23 times as fast as rustfmt on large projects (Igel's
  own crates, rustc's `compiler/`), and about 4 times on single files.
- `--rustfmt`, or arguments for rustfmt after `--`, use rustfmt as before.

#### Linter

- `igl lint` checks a workspace with Igel's own linter, a part of URC. It has 578 of clippy's and
  rustc's lints, under their names, in their groups and with their default levels.
- It reads `[lints]`, attributes, `clippy.toml`, the package's `rust-version` and flags such as
  `-- -D warnings`. `--list` shows all lints, `--explain` what one is about, and
  `--message-format json` gives rustc's JSON for editors.
- `igl lint --fix` applies the suggestions and takes back those that don't compile.
- Results are cached per package. Of packages from registries and Git, only the interface is made.
- It reported nothing on 58 real crates that clippy didn't. `igl clippy` still runs clippy.
  [Lints](docs/lints.md) lists the coverage and the known differences.

#### URC: language and library

- Panics unwind on macOS arm64: `catch_unwind`, drops while unwinding, panics across threads,
  `should_panic`, payloads and hooks, `#[track_caller]` locations, function names in backtraces,
  and `panic=abort` with a process for each test.
- Programs are compiled against the toolchain's own std and libtest by default, not the small
  library that comes with URC (`URC_BUNDLED_STD=1` still uses that). The bundled one gained panic
  hooks and payloads, names of threads and reusable `PathBuf` allocations.
- Native thread-locals, inline assembly, 128-bit saturating arithmetic, funnel shifts, carryless
  multiplication, CRC and SHA-1 instructions, stack probes for large frames, C functions with
  small structs in registers, raw addresses of statics, and safe foreign functions and statics.
- The 3,680 stable functions of `core::arch::aarch64`, with vectors in NEON registers.
- Async closures, generators, trait async functions with a future for each implementation, default
  field values, inherent associated types, trait aliases, `impl Trait` in the bounds of generic
  parameters, enum arguments of const generics, and `derive` rules of declarative macros.
- Closures capture places rather than whole variables. Structs, enums and futures are laid out like
  rustc's, and temporaries, scopes, arrays, arguments and futures are dropped in its order.
- Constants are evaluated by an interpreter for MIR: loops, slices, layouts, `const` calls in types,
  and transmutes checked by layout.
- Debug builds check for undefined behavior where rustc's do.
- Build scripts and procedural macros are compiled with URC as well, and the macros run in the
  compiler (`IGEL_URC_HOST=rustc` uses rustc for them, as older toolchains do by themselves).
- Rust dylibs, `rustc -` (source from stdin), argument files, `--print` of the target's features and
  the host, the toolchain's version, and unstable features refused on stable (`E0554`, `E0658`).

#### URC: checks

- Borrows, moves, initialization and mutability, with lifetimes followed through calls, closures,
  fields, `impl Trait` and destructors, and those written in signatures and bodies.
- Matches are checked for missing cases, impls against their traits and against each other, and
  bounds, declarations of types, signatures, casts, `main` and calls in constants for validity.
- Constants that panic, overflow or aren't a value of their type, arithmetic that always overflows,
  and types, layouts, traits and macros that never end are errors.
- Of rustc's own UI tests, 7,995 of the 8,003 that have to pass do. Of the 12,824 programs that
  rustc refuses, URC refuses 8,604. It still accepts about 4,180, so check with
  `igl check --compiler rustc` before a release. The [roadmap](urc/ROADMAP.md) says what is open.

#### Tests of URC against rustc

- 268 crates of rustc 1.98.1, 231 crates of Bun and the 280 most used crates compile without errors.
  The rustc that URC built runs, and checks all of `core`.
- The test suites of 105 crates (26,319 tests), serde_json, regex, hyper and rayon among them, have
  the same results as with rustc, as do 4,354 of the 4,392 examples in std's documentation.
- New tools prepare newer std sources (1.101 beta and 1.102 nightly) and run upstream std's tests.
  CI runs these tests too, with standalone programs.

### Changed

- URC is faster than rustc at small programs and clean builds: hello world takes 32 ms rather than
  64, and a clean build of an application with 48 crates 3.1 s rather than 5.0. `check` (0.18 and
  0.20 s) and a rebuild after an edit (0.43 and 0.44 s) are about even. Measured on an Apple M5.
  The first edits are slower, until there is an image of the dependencies.
- On macOS, URC starts from memory images of the compiled std and of a crate's dependencies. They
  are made in the background and removed when unused. `URC_IMAGE=off` does without.
- URC links directly, shares compiled functions between the programs of a workspace, compiles
  functions, statics and drop glue in parallel, and remembers the answers of its trait solver.
- URC generates better code: an optimizer that inlines, forwards values and memory, selects values
  without branches, rotates loops and follows ranges, with scalars and vectors kept in registers
  on arm64. Optimized programs still take 1 to 3.5 times as long as LLVM's, and more where
  LLVM vectorizes a loop.
- URC uses idle cores by default: `build.frontend-threads` is `auto` for it unless it is set.
- `igl test --no-fail-fast` goes on building after a failure, and URC retries crates that failed
  together one by one.
- `igl fix` and `igl clippy --fix` go on until there are no suggestions left, not just four times,
  and take back those that broke the code.
- A shared store that reached its size limit is cleaned up in the background, not at the end of
  every build.
- hyprlnk refuses objects with a personality routine of their own in `__compact_unwind`, which it
  doesn't support. hyprlnk and Hyprcross have newer dependencies, and the embedded Hyprcross uses
  a portable LZMA decoder.
- `igel-fmt` and `urc-lint` are new crates, published with the others.

### Fixed

- Fresh test programs were occasionally killed at launch on macOS while Igel stored them.
- A copy of a package reused the original's artifacts although they have its directory in them
  (`env!("CARGO_MANIFEST_DIR")`).
- With resolver 1, packages that build scripts and procedural macros use are built for the host
  separately from those of the program.
- Packages with only tests, examples or benchmarks are accepted.
- Path dependencies inside a workspace count as its members without being listed, and inherit from
  `[workspace.package]`.
- The old key `proc_macro = true` in `[lib]` is recognized.
- Crates compiled with URC see the variables that their build scripts set (`cargo::rustc-env`).
- URC resolves names, macros and their hygiene, editions, globs, re-exports and visibility like
  rustc, and accepts byte order marks and `\r\n` everywhere.
- URC infers types and finds methods like rustc in many more cases, among them operators on
  references, projections, opaque types, closures, smart pointers, coercions and never types.
- URC takes included files and what procedural macros return in the right edition, gives attributes
  of a macro statement to the whole statement, and reports unknown types as `E0425`.
- URC compiles the std of Windows targets, loads procedural macros on Windows and keeps its cache
  under `%LOCALAPPDATA%` there. Programs it builds for Windows and Linux haven't been tested yet.
- Igel builds with Rust 1.89 again, and without warnings from the clippy of Rust 1.101.
- CI installs std's source for the tests that need it, and prepares the upstream std again.

## [2027.1.0-rc.3] - 2026-12-13

- Preserve Windows library paths in long cross-link commands, including Linux musl builds.
- Download rebuilt platform SDKs into a versioned cache.

## [2027.1.0-rc.2] - 2026-12-13

- Fix native SDK extraction and linking for Windows-to-musl and Windows-to-macOS builds.
- Evaluate floating-point rounding and sign operations in URC constants against upstream std.

## [2027.1.0-rc.1] - 2026-12-12

The first test release for the 2027 line, against the 0.1.0 preview.

### Added

- `igl self-update` checks and installs checksummed Igel releases from
  `iglsh/igel`, with support for release candidates.
- Release archives for x86-64 and ARM64 on Windows, macOS, and Linux,
  including musl Linux. The CLI is published on crates.io as `igel`.

- Built-in cross-compilation through Hyprcross, with 40 advertised targets
  across Linux, macOS, Windows, Android, FreeBSD, WebAssembly and bare metal.
  Use `igl build --cross <triple>` or `igl cross build -t <triple>`. Cross builds
  run directly on the host. A target SDK provides native headers and libraries.
  QEMU, Wine and Wasmtime can run supported target executables when installed.
- Bare-metal x86-64 builds use Rust's bundled linker and freestanding Clang
  defaults for C. Projects can provide their own sysroot, linker script and runner.
- Ultra Rust Compiler (URC), formerly Hyprc, is available through
  `--compiler urc`. URC adds shared workspace compilation, source-backed
  metadata, bundled runtime and standard library coverage, and a recipe for
  checking and using upstream standard library sources. Proc macros, build
  scripts, async execution, SIMD, selected ARM64 assembly and multiple library
  outputs have native regression coverage. Rustc remains available for full
  ownership and lifetime checking.
- Compiler, runtime, native HTTP, upstream standard library and cross-target
  smoke suites, with reproducible compatibility reports and new benchmark tools.
  See [URC validation](docs/urc-validation-2026-12-10.md) and
  [cross-compilation](docs/cross-compilation.md).
- hyprlnk (the `hyprlnk/` submodule, github.com/runepm/hyprlnk), a linker
  developed with Igel and built into it, and Igel's default linker
  (`build.linker = "hyprlnk"`; `"default"` keeps the one rustc and Cargo
  choose): it links binaries, tests, build scripts, proc-macros and dynamic
  libraries. It links Windows images for x64, ARM64 and x86 from
  `link.exe`-style command lines — PDBs, identical code folding and
  resources included — in about half the time lld takes on Igel's own build;
  macOS images for arm64, arm64e and x86_64 from ld64-style command lines
  — chained fixups, debug maps, code signatures and Objective-C included — in
  less than half the time of Apple's ld (a quarter of ld64.lld's); and Linux
  executables and shared objects for x86-64, x86, AArch64, ARM, RISC-V,
  POWER, s390x and LoongArch (glibc and musl) from GNU ld command lines, in
  45–65 % of lld's time and 55–70 % of mold's. On Linux it links through the
  target's C compiler (`target.<triple>.linker`, else `cc`), which finds the C
  runtime. `igl __hyprlnk <args>` runs it by hand; it also builds as a
  standalone `hyprlnk` executable.
- rustc-runified (in `rustc-runified/`): the toolchain's own compiler plus
  what a stable `rustc` lacks, which Igel uses whenever it is installed for
  the toolchain in use (`build.compiler = "auto"`; `"runified"` requires it,
  `"rustc"` never uses it; `cargo runified driver --igl` installs it).
  Executables, tests, benches and examples compile against their
  dependencies' metadata as soon as it exists, like libraries, and link once
  every rlib does — the link shows as its own step in `--timings`; and stable
  toolchains get the parallel front end (`build.frontend-threads`), with the
  same output whatever the thread count. Igel's own build from scratch:
  55.4 s → 47.1 s. With a runified toolchain (rustc-runified's patches),
  libraries also write their `.rmeta` before monomorphization, so dependents
  start sooner (a chain of libraries builds 3.7% faster), and derive macros
  known to be pure are cached in the workspace's incremental builds.
  `igl doctor` reports it.
- `igel-bench` (in `bench/`): benchmarks Igel against Cargo on generated
  workspaces or a copy of any project — startup, cold builds, no-op builds,
  rebuilds after edits, cache reuse, tests, inspection commands, disk and
  memory — with JSON, Markdown and HTML reports and a regression check.
- `igl doctor` checks free disk space and memory per parallel job.
- "Did you mean" for misspelled `-p` packages and commands (`igl buidl`); a
  test filter that matches nothing says so.
- `igl audit`: RustSec/OSV advisories (vulnerabilities with CVSS scores,
  unmaintained, unsound, malicious) and yanked releases in the lockfile, with
  the dependency path and the fix; cached database, `--deny`, `--ignore`,
  `audit.ignore`, JSON output.
- `igl coverage`: source-based coverage of the workspace's tests; summary,
  missing lines, LCOV, JSON, Cobertura and HTML reports, `--fail-under`.
- `igl metadata` lists every package with its dependencies, targets and
  features, and resolve nodes with `deps`/`dep_kinds`, matching
  `cargo metadata` (ids included).
- `igl test` shows a live line while tests run: binaries done, tests passed
  so far (counted as they finish), and what is running with its progress and
  time. `igl coverage` shows its merge and report steps.
- `igl test --failed`: builds and runs only the tests that failed last
  time, by exact name; repeated, it narrows down to what is still broken,
  and runs everything once nothing is. A failed run points to it.
- `igl test --test-jobs N` / `test.jobs`: how many test binaries run at once.
- `igl test --timeout 10m` / `test.timeout`: a test binary that runs longer
  is stopped and reported as failed, naming the tests that had not finished,
  so a hung test cannot hang a CI job.
- The live test line names tests libtest reports as running for over a
  minute.
- Tests get `CARGO`, `CARGO_MANIFEST_PATH` and every `CARGO_PKG_*` variable at
  run time, as Cargo sets them.

### Fixed

- Cross builds select a Clang that can emit the target's objects. Native build
  scripts receive target archivers, SDK headers for bindgen, isolated target
  pkg-config search paths, and an LLVM import-library tool for Windows GNU.
  SDK packaging checks catch missing MinGW and i686 glibc headers and a missing
  SPARC64 dynamic loader. A failed build script reports its compiler diagnostics.
- Mach-O linking preserves chained fixups and segment layout, and handles
  additional Objective-C symbol references.
- Igel fingerprints native tools and their flags for caching, preserves
  multiple native artifacts from URC, and tracks source and environment changes
  across native dependency builds.
- `igl check` can reuse a previous full build across the dependency graph.
  Coverage builds on macOS use the toolchain linker to retain profiling records.
- Igel and the embedded URC pass the locked workspace check on Rust 1.89.
- After a toolchain update, rustc-runified quietly stopped compiling: a driver
  works only with the toolchain it was built for, so builds fell back to plain
  `rustc` and `igl doctor` said nothing. Doctor now warns when the driver is
  installed only for other releases, with the command that builds it for the
  one in use.
- `igl test --target <triple>` warned that test binaries run directly on this
  machine even with a runner configured (`target.<triple>.runner` or
  `CARGO_TARGET_<TRIPLE>_RUNNER`), which runs them; it now warns only without
  one.
- Where the store can't hard-link into the target directory (another file
  system, or another mount of the same one, as with a container's bind mounts
  of the project and `~/.igel`), every build copied each artifact out of the
  store again and hashed the copy: a build with nothing to do took 1.5 s
  instead of 30 ms on hyprcross itself. Copies now carry the stored file's
  modification time, and one of the same length and time counts as restored.
- An inherited `HYPRLNK_CC` chose the C compiler hyprlnk links through for
  targets that name none, host build scripts included: in a cross container
  exporting the target's compiler they failed with "unrecognized command-line
  option '-m64'". The variable is now always set for the links Igel runs
  (empty means `cc`), and so can't differ from what the cache key says.
- A missing C cross compiler (`failed to find tool "riscv64-linux-gnu-gcc"`)
  was reported as a missing host compiler, with `pacman -S base-devel` and the
  like as the fix. The hint now names the cross compiler, its package where
  distributions have one.
- A build script's stored result could carry another project's absolute
  paths into a build: a project restored `ISLE_DIR`, link search paths or
  `DEP_*` values pointing into the target directory of whichever project ran
  the script first, failing with "couldn't read `…/out/isle_numerics.rs`"
  (cranelift-codegen) or "could not find native static library
  `WebView2LoaderStatic`" once that directory was gone. Paths into the
  script's `OUT_DIR` and package are now stored portably (Windows 8.3 short
  names included) and relocated on restore; results that cannot be relocated
  are kept per project. Results stored by earlier versions are not used.
- Crates built by different projects did not fit together: registry crates
  compiled in whatever directory `igl` was started from, which rustc hashes
  into a crate's identity, and a store entry could then name a build of its
  dependency the store did not hold — a later build failed with "can't find
  crate for `tracing`" or "found possibly newer version of crate". Crates
  outside the project compile in their package root, as with Cargo; every
  stored crate records the builds of its dependencies it was compiled
  against and is restored only next to them (otherwise compiled again, and
  its entry replaced); nothing compiled against a build that differs from the
  stored one is stored. Entries from earlier versions are not reused, so
  everything compiles once.
- A build failed with "the dependency resolution does not contain `combine` →
  `bytes 0.5.6`" when a dependency had an optional dependency nothing switches
  on (Cargo leaves those out of the lockfile, and so does Igel). The version
  resolver also no longer resolves a renamed optional dependency (`bytes_05 =
  { package = "bytes" }`) because another one on the same package is on.
- Windows: a crate whose earlier build was still in the target directory
  (back on a branch, an edit undone) compiled again instead of coming from
  the store — a rename cannot replace a read-only file there, and every
  restored output is one. It is now replaced atomically.
- Windows: `igl install` could not upgrade a program it had installed;
  `igl watch` ran again for changes to files git ignores; compiler messages
  named files with mixed separators (`app\src/main.rs`); package ids in
  `igl metadata`, JSON messages and `igl pkgid` were not URLs
  (`path+file://C:\…`, now `path+file:///C:/…` as from Cargo).
- Windows: memory is watched as on Linux and macOS (what is available, and
  each compiler's peak), so a big build holds back new compilers instead of
  running the machine out of memory.
- A feature a local dependency lacks is an error on every platform, as with
  Cargo — also when the dependency is for another platform only.
- `igel-bench` counted a file hard-linked into several directories once per
  link on Windows, overstating disk use.
- A lockfile pinning a release newer than the registry index cached on the
  machine (after `cargo update`, or a teammate's commit) was quietly
  re-resolved to an older release, rewriting `Cargo.lock`; Igel now fetches
  the index as Cargo does (offline, it says so instead).
- Clear messages instead of low-level errors: no Rust toolchain (or a
  `rustup` without a default toolchain), a full disk (rustc and linkers crash
  with a bus error there; Igel now names the cause, and warns before a build
  when under 1 GiB is free), network and TLS failures (with what to check).
- `edition = "2099"` and `version = "1.x"` are errors, as in Cargo.
- TOML errors in manifests print once, naming the file once.
- Doc tests run after the test binaries, as with Cargo: run first, a failing
  doc test could stop the run before a failing unit test was reported.
- `igl watch` no longer restarts forever when a run writes into the project
  (a JUnit report, logs, test snapshots): changes to files git ignores don't
  count. It says which file set off a run.
- A credential helper (`cargo:libsecret`, an external provider) that exits
  before reading its input is an error, instead of silently ending
  `igl login`/`publish` with SIGPIPE.
- Building Igel itself with Cargo recompiled `igel-cli` on every build in a
  clone without `.git/packed-refs` (its build script watched the missing
  file); in a worktree it watched the wrong refs.
- A failed test binary's output is followed by one blank line, not three.
- `igl test -q` prints the result line; a binary killed by a signal counts as
  a failed test; a failed download no longer reports "downloaded".
- A crash (a bug in Igel) prints what happened and where to report it.
- Igel compiles cleanly for Windows (two Unix-only assumptions); CI checks
  Windows and runs on pushes to `master`. The whole test suite passes on
  Windows and runs there in CI, registry tests included (they no longer need
  `tar` and `sha256sum`).
- The install scripts take `--version 2027.0` (not only the full tag), say
  what is wrong with a bad option, install the native build under Rosetta,
  refuse musl-based Linux (the builds need glibc) with how to build from
  source, show the `PATH` line for the user's shell, and replace a running
  `igl` safely. The Intel macOS release builds on a supported runner image.
- `igl self uninstall --purge` refuses to delete a `IGEL_HOME` that is the
  home directory, a file system root, or holds nothing of Igel's.
- `igl self update` uses Igel's network settings (CA bundles, proxy) and no
  longer gives up on a slow download after 30 seconds.
- A dependency cycle made the build hang; it is now an error naming the cycle.
- A build script could be served another project's script output when both
  had a package of the same name and version (script records named files by
  absolute path and were shared between different scripts).
- `[patch."<git url>"]` was ignored; `default-run` was ignored by `igl run`.
- `--target` outputs are in `target/<triple>/<profile>/`, as with Cargo.
- Manifests Cargo refuses are refused: no library or binary, a feature naming
  nothing, `dep:` on a non-optional dependency, a feature a local dependency
  lacks, two members with one name, packages named `test`/`std`/`core`/….
- A test binary killed by a signal says which signal.
- Tests failed now and then when run again unchanged: test binaries ran side
  by side, so tests in different binaries sharing a port, a file or a
  database collided. They now run one at a time by default, as with Cargo,
  while the build continues.
- `igl test` waited until a process a test had started (a server it did not
  stop) exited, as that process held the output pipe open.
- A freshly linked test binary could fail to start with "text file busy".
- A `igl build` or `igl test` sharing a target directory with a concurrent
  one could put a read-only store file where the other's compiler was
  writing, failing its build.
- `igl coverage` and ordinary builds replaced each other's files (they share
  file names); the instrumented build has its own directory now.
- A target directory or store inside a package (`--target-dir out`, a CI's
  `IGEL_HOME=$PWD/.cache`) counted as the package's source, so nothing was
  ever cached. Both are marked with `CACHEDIR.TAG` and left out.

### Changed

- The help command uses an ASCII hedgehog drawn from the Igel logo, with
  distinct eye and nose marks in monochrome terminals. On wide terminals,
  it sits beside the command categories.
- CI checks URC and upstream standard library compatibility. Release packaging
  includes the changelog and checksums, requires the requested target artifact,
  and publishes tags ending in a prerelease suffix as prereleases.
- Benchmark reports compare rustc, Cargo and URC with more control over native
  workspaces and Hyprlift. Compiler progress and test summaries expose more
  detail without requiring verbose logs.
- A crate of the project is keyed by the files rustc read for it (its
  modules, `include_str!`/`include_bytes!` files), recorded after it
  compiles, instead of by every file of its package. Editing an integration
  test, a README or a doc, or a log file appearing in a package no longer
  recompiles the package's library and everything that depends on it (in a
  25-crate workspace, a new file in the bottom crate rebuilt 21 crates; now
  none). A crate with a build script is keyed by what it read and its
  script's result, so editing `tests/` of a package whose build script
  embeds the git commit (or generates code from a watched file) no longer
  rebuilds its library either.
- Quick commands on small projects no longer start a thread pool for two or
  three items of work: its spinning workers made their time erratic.
- Less work when nothing changed, measured on a 73-crate workspace (no-op
  `check`/`build`/`test --no-run`: 32/39/37 ms, Cargo 65/93/88 ms): unit keys
  are hashed once instead of twice (the per-part breakdown for `igl
  explain` is only worked out for units whose key changed), plain workspace
  member paths are not expanded as globs (which stat every directory from
  the file system root down), and canonical paths are remembered.
- The README is a short introduction; the reference documentation moved to
  `docs/` (installation, commands, compatibility, settings, testing, caching,
  CI, supply chain, …). Install with `curl -fsSL https://runepm.com/install.sh | sh`.
- Compiler probes are shared by every project and checkout that selects the
  same toolchain, and the host's cfg is asked for alongside them: a first
  command in a new project or on a fresh CI machine starts fewer compilers.
- `igl test` builds first the test binaries that ran longest last time (and
  the programs their tests start), so the long ones start earlier.
- Faster offline resolution (about 35 %): mimalloc as the allocator, and a
  binary copy of each parsed index file beside it.
- Test results are printed as each binary finishes rather than in a fixed
  order (reports keep the fixed order).
- `igl coverage` merges and exports at the same time, and its own test
  suite runs faster (Igel's: no fixed sleeps, a Nagle stall in a test server
  gone).

### Known limitations

- URC is experimental. It lacks full Rust ownership and lifetime checking.
- The 40-target build matrix used repaired local i686 Linux GNU, SPARC64 and
  Windows GNU SDKs. Those SDK archives still need regeneration for automatic
  download. Big-endian PowerPC64 and SPARC64 also require target GNU linkers.
  The matrix ran the native macOS and two WASI executables.

## [0.1.0] - 2026-09-29

The preview release: a Cargo-compatible build system and package manager for
Rust that builds with `rustc` directly and reuses compiled artifacts through
a content-addressable store.

### Building
- Content-hash fingerprinting, `.rmeta` pipelining, critical-path scheduling
  weighted by measured compile times; build scripts as their own step.
- About 1.3 compilers per core sharing one GNU jobserver; starting a job never
  waits behind other crates' codegen threads.
- Memory-aware admission: each compiler's peak memory is measured and a unit
  waits until what it needs is free. `build.low-priority` runs compilers niced.
- `build.feature-unification = "workspace"` (and Cargo's
  `resolver.feature-unification`): any subset of a workspace shares dependency
  builds.
- `build.sandbox`: build scripts and proc-macros run with no network and
  nothing writable outside the build (Linux namespaces, macOS `sandbox-exec`);
  `build.sandbox-network` allow-lists packages.

### Store
- Immutable, verified artifacts shared across projects, profiles and targets;
  shared directories and Cairn servers as remote stores; `igl cas export/import`.
- Automatic size cap (a tenth of the disk, 5–50 GiB), removal after 30 days
  unused, zstd compression after 7 days unused.
- `igl cas pin` / `unpin` / `pins`: a workspace's entries survive cleanup.

### Resolution
- Byte-identical `Cargo.lock` with Cargo on a 469-package corpus.
- PubGrub for version conflicts the walk cannot settle, with an explanation
  when none can be; releases whose dependencies do not exist are skipped.
- The binary lockfile carries the fingerprint of the inputs it was resolved
  from and is written atomically, so a lockfile from another resolution is
  never trusted (fixes a spurious "undeclared crate").

### Testing
- Pipelined test runner: retries with flaky-test detection, JUnit and JSON
  reports, `--cached` results, and `--schedule tests` to schedule batches of
  tests across every binary at once.

### Commands and UX
- Compact grouped help with an interactive pager; `igl tree`, `why`,
  `features`, `graph`, `outdated`, `upgrade`, `unused`, `sbom`, `affected`,
  `watch`, `doctor`, `explain` and the Cargo commands.
- `igl version -v`, `igl completions <shell>`; library warnings print like
  Igel's own.

### Distribution
- `install.sh` (checksummed release download), CI and release workflows for
  Linux and macOS on x86_64 and aarch64.
