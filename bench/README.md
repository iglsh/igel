# `igel-bench`: Build System Benchmarking Suite

For the independent compiler's demand-driven backend, run
`python3 bench/hyprlift.py --compiler urc/target/debug/urc --output /tmp/hyprlift.json`
from the workspace root after building urc. Optional `--before PATH` compares a
saved baseline compiler using interleaved fresh processes. This checks executable
output and reports object emission separately from native linking, at O0 and O2.
It measures a few fixtures, not whole-workspace or universal Rust compatibility.

For shared native workspace compilation, generate four chains of small std-using
libraries and two executables, then compare actual builds and execute both outputs:

```sh
python3 bench/native_workspace.py /tmp/urc-native-202 --crates 200
python3 bench/compare_compilers.py --project /tmp/urc-native-202 --mode build \
  --cold-runs 3 --warm-runs 5 --verify-bin first --verify-bin second
```

Add `--release` for release builds, `--igl PATH` for a saved baseline, or
`--urc-batch off` for the per-crate frontend. The comparison uses fresh target
directories for cold samples, disables Igel artifact restoration on cold runs,
and defaults to a private writable Igel cache under the experiment directory.
`--igel-home PATH` overrides that cache. Raw commands, logs, versions and runtime
checks are retained. The [2026-11-04 report](../urc/docs/native-workspace-performance.md)
includes baseline/candidate samples and the limits of this synthetic workload.

`igel-bench` is an automated, rigorous benchmarking framework designed to compare Igel and Cargo across everyday developer workflows: cold builds, no-op checks, incremental code edits, branch switching, test execution, and project graph queries.

## Quickstart

Build the benchmark runner and launch a benchmark suite:

```bash
# Build release binaries
cargo build --release -p igel-cli -p igel-bench

# Run quick benchmark suite (~10 minutes: tiny and medium workloads)
./target/release/igel-bench run

# Run full comprehensive suite (includes large workloads and release profiles)
./target/release/igel-bench run --suite full

# Run every workload and scenario with Igel's urc compiler (Cargo uses rustc)
./target/release/igel-bench run --suite full --compiler urc

# Benchmark your own codebase
./target/release/igel-bench run --project ~/src/my-service --edit-core crates/core/src/lib.rs

# List all available workloads and scenarios
./target/release/igel-bench list
```

## Generated Reports

Benchmark results are saved automatically to `./igel-bench-results/<timestamp>/`:
- `results.json`: Full machine-readable dataset containing raw metrics for every run.
- `report.md`: GitHub-flavored Markdown summary tables and speedup factors.
- `report.html`: Interactive HTML report with charts, peak memory plots, and CPU consumption graphs.

Reports are saved progressively after each workload finishes, preserving completed data even if a benchmark is interrupted.

`--compiler rustc|urc` selects Igel's compiler for setup, warm-up and measured
commands; the default is `rustc`. The choice is recorded in `results.json` and
the reports. Cargo remains the rustc control. Caller `URC` and `IGEL_*`
overrides are removed before applying this selection, so `urc` uses the
compiler embedded in the selected `--igl` binary.

Setup, warm-up and measured-command failures are reported as failures, and the
runner exits unsuccessfully after saving its reports if any measurement failed.
Failed measurements are excluded from speedup comparisons.

## What Scenarios Are Measured

Every scenario executes identical commands for both tools from identical initial states:

| Category | Scenarios | Workflow Evaluated |
| :--- | :--- | :--- |
| **Startup** | `startup` | CLI initialization overhead via `--version`. |
| **Cold Build** | `cold-build`, `cold-check`, `cold-release` | Compiling with an empty target directory and empty cache (fresh machines, uncached CI). |
| **Disk Footprint** | `disk` | Total disk bytes consumed after a clean build (including CAS artifacts). |
| **No-Op Latency** | `noop-build`, `noop-check`, `noop-test` | The overhead of determining that all targets are up to date. |
| **Incremental Edits** | `edit-leaf`, `edit-core`, `edit-leaf-check`, `edit-test`, `edit-unread` | The inner edit-compile-test loop at the leaf, core, and build-script levels of the dependency DAG. |
| **Cache Invalidation** | `fresh-checkout`, `branch-switch` | Checking out previous commits or switching branches back and forth. |
| **Test Runner** | `test-run` | Executing compiled test suites. |
| **Project Queries** | `metadata`, `tree`, `lockfile` | Language server queries and dependency tree generation. |

## Standard Workloads

`igel-bench` generates deterministic, standalone synthetic workspaces requiring zero network access:

- `tiny`: 2 crates (a library and binary application) measuring pure tool overhead.
- `medium`: 25 crates in 4 hierarchical layers, typical of mid-sized microservices.
- `large`: 73 crates across 6 layers, representative of enterprise multi-crate workspaces.

You can benchmark any real-world repository using `--project DIR`. The runner creates a temporary working copy (leaving out `.git` and `target/`), ensuring your original repository is never modified.

## Methodology & Statistical Rigor

Benchmarking compilers reliably requires eliminating external system noise:

- **Interleaved Execution**: Runs alternate strictly between tools (`igl`, `cargo`, `cargo`, `igl`...) to prevent thermal throttling or background system load from skewing comparisons.
- **Process Isolation**: Each tool operates within its own directory copy and isolated cache environments.
- **Warm-Up Cycles**: Inexpensive scenarios run unrecorded warm-up iterations to prime OS disk caches.
- **Precise Telemetry**: Measures wall-clock time, user+system CPU time across child processes via `wait4`, and peak resident memory (RSS).
- **Environment Sanitization**: Strips caller environment overrides (`CARGO_TARGET_DIR`, `RUSTFLAGS`, `RUSTC_WRAPPER`, `IGEL_*`) to guarantee parity.

## Detecting Performance Regressions in CI

Use `compare` to enforce performance budgets:

```bash
# Benchmark baseline commit
igel-bench run --out /tmp/bench-base

# Benchmark candidate commit
igel-bench run --out /tmp/bench-candidate

# Compare with automated statistical significance threshold
igel-bench compare /tmp/bench-base/results.json /tmp/bench-candidate/results.json --threshold 10
```

`igel-bench compare` checks for statistically significant regressions against Cargo as an internal control. If candidate performance degrades beyond the noise margin across all runs, the command exits with code 1, making it a reliable automated CI gate.
