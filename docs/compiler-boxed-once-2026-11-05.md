# Boxed consuming callbacks and ownership cleanup, 2026-11-05

Final validation and matched measurements are in the
[2026-11-06 follow-up](compiler-cleanup-2026-11-06.md).

Native `Box<dyn FnOnce(...) -> ...>` calls now execute correctly. This closes
the backend limitation identified in the [opaque-alias follow-up](compiler-opaque-aliases-2026-11-05.md).
It also fixes allocation leaks after unboxing values and capture leaks after
partially moving a closure. Igel and standalone urc have been rebuilt.

## Implementation

A by-value trait-object receiver is an unsized place, rather than a stored
wide-pointer value. Code generation now obtains its address and metadata from
that place. By-value vtable entries use a MIR adapter that moves the concrete
receiver from its erased address and calls the ordinary implementation with
its concrete ABI. This covers closures, function items, function pointers and
user implementations, including zero-sized and large receivers. Ordinary
reference receivers retain their existing ABI.

Virtual calls now save the receiver once and reuse the saved data address and
function-pointer slots, avoiding the previous second wide-pointer copy.

Move-out sites track a box's contents separately from its allocation. The
contents are destroyed or transferred first; shallow box cleanup then frees the
allocation and drops its allocator without destroying the transferred value
again. Closures with partial moves track the remaining owned captures
individually. Ordinary boxes and closures retain their single cleanup state;
the additional states are introduced only where projected moves require them.

The saved compiler leaks a box allocation in a small unboxing program: one
allocation, zero deallocations, one destructor. Rustc and updated urc both
produce one allocation, one deallocation and one destructor. The exact source,
commands and outputs are recorded in
`.igel/dyn-once-2026-11-05/unbox-leak-comparison.json`.

## Validation

- **96** run-pass programs at both optimization levels (**192 executions**).
- **54** compiler regressions, **15** invalid-program comparisons with rustc,
  **39** compiler workspace unit tests, and **11** native ABI tests pass.
- The three new programs also compile at O0/O2 for Apple arm64 and x86-64,
  execute on the host, and match rustc's checked results. Cases include nested
  callbacks, large captures and returns, floating-point arguments, the consuming
  supertrait slots of `Fn`/`FnMut`, custom callable destructors, nonzero-sized
  allocators, uncalled callbacks and partial moves.
- Counting allocators check balanced allocation/deallocation and destructor
  counts. A custom allocator checks that deallocation precedes its destructor
  and receives the correct dynamic layout.
- **14** Igel native integration tests pass. The new cross-crate callback case
  runs in both batch modes, verifies cache reuse, edits the producer and executes
  the rebuilt result.
- Process, filesystem, procedural-macro, native-dependency and test-harness
  checks pass. The configured upstream `std` metadata probe still succeeds.

Raw logs, frozen compiler binaries and measurement scripts are under
`.igel/dyn-once-2026-11-05/`.

## Limits

These changes extend native execution and ownership cleanup. They do not
establish full Rust conformance, native upstream-standard-library support or
complete compiler self-hosting. Existing borrow/lifetime checking and panic
unwinding limitations remain. Cross-architecture checks link both architectures
and execute only the host architecture.
