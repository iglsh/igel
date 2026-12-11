# Named opaque types and closure inference, 2026-11-05

The configured upstream `std` metadata probe now succeeds, compared with 24
diagnostics from the saved compiler. This follows the
[previous optimization and stability pass](compiler-optimization-and-stability-2026-11-05.md).
The before and after commands, compiler hashes, logs and generated metadata paths
are recorded in `.igel/compiler-followup-2/upstream-std.json`.

## Compiler changes

Opaque bounds are now read from type aliases as well as function signatures.
Consumers of aliases such as `LazyResolve` and the nested opaque predicates in
`SplitPaths` can use their declared `FnOnce`/`FnMut` bounds and associated outputs.
This alone reduced the probe from 24 diagnostics to three.

HIR preserves the resolved alias definitions in `#[define_opaque(...)]`.
Defining functions infer hidden types for named aliases without type or const
parameters. Hidden types are keyed by both owner and opaque index, keeping two
different named aliases, and named/anonymous opaque returns, separate. Defining
uses must agree on the hidden type. Missing defining attributes, conflicting
types, incorrect return bounds and unlisted generic captures are rejected.
An iterative dependency walk rejects cyclic hidden aliases with `E0720` before
code generation; a valid chain of different aliases remains supported.
Native normalization looks up defining bodies through a precomputed index.
Signature-only dependency parsing retains these bodies because auto traits such
as `Send` can depend on the hidden type even when absent from the alias bounds.

Constructor arguments now receive trait-object closure signatures as hints.
For example, `Box::new(|x| Box::new(move || x + 1))` can infer the nested return
coercion from its expected boxed callable type. The constructor still takes a
concrete, sized closure. The final smart-pointer coercion checks the trait bounds.

## Validation

Three alternating release-host before/after pairs compiled the same final
workspace source, offline and locked, into fresh target directories with
`--rebuild-all`. All six builds compiled **220 units with zero cache hits**;
all **18** generated-tool `--version` smoke checks passed. Host build scripts
and procedural macros use rustc; target compilation uses embedded urc.

| Measurement | Before median | Final median |
| --- | ---: | ---: |
| Whole workspace command | 24.386 s | 24.394 s |
| Type checking | 3.077 s | 2.973 s |
| hyprlnk native emission | 1.204 s | 1.133 s |
| igl native emission | 4.050 s | 4.003 s |

The whole-command median is unchanged. These phase observations do not establish
a reliable further build-speed gain. Native emission includes demanded MIR
construction. Three subsequent unchanged builds restored all 220 units with
zero compilations in 427, 97 and 98 ms. The detailed measurements and binary
hashes are in `measurements.json`; cache results are in `warm.json` under the
evidence directory.

- All **93 run-pass programs** compile and execute at both optimization levels
  (**186 executions**).
- **54** compiler regression tests and **15** invalid-program cases compared
  with rustc pass. The latter include missing defining attributes, incompatible
  hidden types, wrong closure outputs, generic captures and cyclic aliases.
- **11** native ABI tests, including Apple arm64/x86-64 linking, pass.
- **39** compiler workspace unit tests and **13** Igel native integration tests
  pass.
- A dedicated dependency test emits producer metadata and a library, checks a
  consumer in signature-only mode, then compiles and executes the consumer. Its
  named callable proves `Send` through its hidden type without declaring that
  bound explicitly.
- The new valid fixtures were also checked with rustc. The saved urc rejects
  the named-alias and nested-boxed-closure fixtures; the updated compiler accepts
  them. Existing impl-selection behavior is checked by a third fixture covering
  concrete nested arguments, const generics, blanket impls and projections.

Raw logs, fixture comparisons and measurements are under
`.igel/compiler-followup-2/`. The Igel debug and release binaries and standalone
urc binary have been rebuilt. Formatting and whitespace checks pass.

## Limits

The upstream probe uses installed Rust source, source interfaces for `core`,
`alloc`, `cfg_if` and `hashbrown`, and `--cfg backtrace_in_libstd`. It checks and
emits metadata for that configuration; it does not establish native upstream
standard-library support or full Rust conformance.

Named aliases with type/const parameters and general cross-function hidden-type
inference still need work. Existing lifetime and borrow-checking limitations
remain. Native invocation of a boxed `dyn FnOnce` still fails with an unsupported
wide receiver; a metadata regression covers the nested closure inference that
now reaches that backend limitation. The executable nested-box regression uses
`dyn Fn` and verifies its results at both optimization levels.
Generated-tool smoke checks do not establish full native compiler self-hosting.
