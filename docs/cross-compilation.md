# Cross-compilation

Igel builds, tests, and runs for other targets through the bundled
[hyprcross](../hyprcross/README.md) integration. hyprcross runs directly on the host, installs
small target SDKs when required, and configures [hyprlnk](../hyprlnk/README.md) or the target's
default linker.

## Building for another target

These forms are equivalent:

```sh
igl build --cross aarch64-unknown-linux-gnu --release
igl cross build -t aarch64-unknown-linux-gnu --release
```

`--cross` works with `build`, `check`, `test`, `run`, `bench`, `clippy`, and `doc`. Supply the
target as its value, with `--target`, or through `cross.default-target`.

```sh
igl test --target x86_64-pc-windows-gnu --cross
igl config set cross.default-target aarch64-unknown-linux-gnu
igl build --cross
igl run --cross -- --help
```

Igel keeps its usual package, feature, profile, and test-filter options. The first build may
download an SDK; later projects reuse it from hyprcross's data directory.

## Commands

| Command | Purpose |
| :--- | :--- |
| `igl cross build`, `check`, `test`, `run`, `bench`, `clippy`, `doc` | Run the matching Igel command for a target |
| `igl cross targets` | List supported targets |
| `igl cross doctor` | Check SDKs, linkers, and runners |
| `igl cross init -t <triple>` | Set the project's default cross target |
| `igl cross clean` | Remove build output |

Foreign Linux tests and programs run through QEMU when it is installed. Windows GNU targets
can use Wine, and WASI targets can use Wasmtime. A runner is optional for building.

## Bare-metal x86-64

Build a freestanding ELF executable with `igl build --cross x86_64-unknown-none`. The
target uses `core` and supports `alloc` with a project-supplied allocator. Executables
provide their own entry point and panic handler. Kernel or firmware projects can supply
a linker script and a runner for their chosen boot environment.

## Verifying target support

Run the target matrix against a locally built Igel binary from the workspace root.

```sh
cargo build -p igel-cli --bin igl
python3 hyprcross/scripts/test-targets.py --igl target/debug/igl --native
```

The matrix compiles and links Rust and a C static library for every advertised target.
It also runs the programs where it detects a compatible runner. The report and per-target
logs are saved under `hyprcross/target/target-matrix` by default. The matrix builds offline,
so `--native` needs `cc` and its dependencies in the builder's cache. Set `IGEL_HOME` to an
Igel home where those dependencies are already cached, or omit `--native` for a Rust-only run.

## Settings

`igl config set` writes settings to `~/.igel/config.toml`, or to the project's `Igel.toml`
with `--project`. `IGEL_CROSS_*` environment variables override configuration.

```toml
[cross]
default-target = "aarch64-unknown-linux-gnu"

[cross.target.aarch64-unknown-linux-gnu]
env = { OPENSSL_STATIC = "1" }
```

A project's `Hyprcross.toml` or `Cross.toml` is also read. SDK locations can be overridden with
`HYPRCROSS_SDK_PATH` or the target-specific form described in
[hyprcross's configuration reference](../hyprcross/docs/configuration.md).
Set the target-specific variable to supply an optional C sysroot for a self-contained
target such as WASI or bare metal.

For crates that use `pkg-config`, Igel searches the target SDK for `.pc` files and uses
the SDK as the target sysroot. To add a directory of target `.pc` files, set
`TARGET_PKG_CONFIG_PATH` or `PKG_CONFIG_PATH_<target>` with underscores in the target name.
To use an existing cross-toolchain configuration, set `TARGET_PKG_CONFIG` or
`TARGET_PKG_CONFIG_SYSROOT_DIR`. The target SDK or external toolchain must supply the actual
headers and libraries for each native dependency.

`bindgen` receives the target SDK's header search options. A project with its own
Clang configuration can provide `BINDGEN_EXTRA_CLANG_ARGS_<target>` or
`BINDGEN_EXTRA_CLANG_ARGS`.

## Troubleshooting

- Run `igl cross doctor` to see missing target components.
- Add `-v` to print the invoked builder, linker, and runner commands.
- Reinstall an invalid SDK with `hyprcross sdk remove <target>` followed by `hyprcross sdk install <target>`.
- If a native build script fails, check the C compiler and target SDK diagnostics in the
  build log. Install full LLVM if the host Clang lacks the target backend. On macOS, the
  `powerpc64-unknown-linux-gnu` and `sparc64-unknown-linux-gnu` targets also need their
  target GNU linker on `PATH`.
- See [hyprcross's troubleshooting guide](../hyprcross/docs/troubleshooting.md) for linker and runner details.
