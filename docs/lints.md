# Lints

`igl lint` checks the workspace's packages with Igel's own linter, a part of URC, its Rust compiler. The lints are clippy's and rustc's, by the same names, in the same groups and with the same default levels, so attributes and manifests written for clippy work as they are.

```bash
igl lint                          # Lint the workspace
igl lint --all-targets            # Tests, examples and benchmarks too
igl lint --fix                    # Apply the suggestions, those that still compile
igl lint -- -D warnings           # Fail on any finding, for CI
igl lint -- -W clippy::pedantic   # Turn on a group
igl lint --explain len_zero       # What a lint is about, and an example
igl lint --list                   # All lints there are, by group
```

`igl clippy` still runs the real clippy, with rustc.

## Levels

In the order in which they count, the later ones over the earlier:

1. the lint's default,
2. `[lints.rust]` and `[lints.clippy]` in the manifest or its workspace,
3. flags after `--`: `-A`, `-W`, `-D`, `-F`, `--force-warn`, `--cap-lints`,
4. `#[allow]`, `#[expect]`, `#[warn]`, `#[deny]` and `#[forbid]` in the source.

A lint that this linter doesn't have may be named in all of these; it just never finds anything.

`clippy.toml` or `.clippy.toml` is looked for like clippy does it, from the package's directory up or in `CLIPPY_CONF_DIR`. The package's `rust-version` and `msrv` keep rules from suggesting what's too new.

## Output

Findings look like the compiler's messages. `--message-format json` gives the same JSON as rustc, with the suggestions in it, so editors can show and apply them.

Results are cached per package like those of any other compilation: a package is linted again when its source, dependencies, lint flags or `clippy.toml` change. Packages from a registry or Git aren't linted, nor checked for errors: only their interface is made. Lints never run in `igl build`, `check` or `test`, whichever compiler they use.

## Fixes

`igl lint --fix` applies the suggestions marked as safe to apply, compiles the result and takes back those that broke it. It wants a clean working tree, or `--allow-dirty`, `--allow-staged` or `--allow-no-vcs`.

## What's there

| Group | Default | Lints |
| :--- | :--- | ---: |
| `clippy::correctness` | deny | 54 of 67 |
| `clippy::suspicious` | warn | 64 of 87 |
| `clippy::style` | warn | 137 of 160 |
| `clippy::complexity` | warn | 119 of 146 |
| `clippy::perf` | warn | 34 of 40 |
| `clippy::pedantic` | allow | 58 of 149 |
| `clippy::nursery` | allow | 7 of 51 |
| `clippy::restriction` | allow | 35 of 137 |
| `clippy::cargo` | allow | 0 of 5 |
| rustc, denied | deny | 11 of 47 |
| rustc, warned about | warn | 56 of 137 |
| rustc, allowed | allow | 3 of 61 |

Many of rustc's others are about features of the compiler itself or of nightly.

A rule that can't be sure stays silent, so some of these find less than clippy does. Known differences:

- Expectations (`#[expect]`) that nothing meets aren't reported.
- Findings in code that a macro of another crate makes are dropped.
- What a crate has to compile with URC for: one that URC can't compile isn't linted.
- `forbid` of a group doesn't stop `allow` of a lint in it.
- `unused_doc_comments` doesn't look at macro calls, nor `bare_trait_objects` at the header of an `impl`.

`cd urc; python3 tools/lint_ui.py` and `tools/lint_crates.py` compare the linter with clippy's own tests and with clippy on real crates.
