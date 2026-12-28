//! A formatter of Rust source code.
//!
//! The lexer and the parser in `syntax`, `verify`, `keep`, `files`, `modules` and `diff` are its
//! own. How code is laid out, which is everything that works on a `Shape`, is ported from rustfmt
//! 1.9 (<https://github.com/rust-lang/rustfmt>, MIT or Apache-2.0, copyright The Rust Project
//! Developers), so that the output is the same.

// Most of the ported code has these; it stays close to the original to follow its changes.
#![allow(
    clippy::match_like_matches_macro,
    clippy::too_many_arguments,
    clippy::vec_box,
    clippy::wrong_self_convention
)]

mod attr;
mod chains;
mod closures;
mod comment;
pub mod config;
pub mod diff;
mod expr;
mod files;
mod flat;
mod formatting;
mod header;
mod imports;
mod items;
mod keep;
mod layouts;
mod lists;
mod macro_args;
mod macros;
mod matches;
mod missed_spans;
mod modules;
mod overflow;
mod pairs;
mod patterns;
mod range;
mod reorder;
mod rewrite;
mod shape;
mod skip;
mod sort;
mod source_map;
mod spanned;
mod stmt;
mod string;
pub mod syntax;
mod types;
mod utils;
mod verify;
mod vertical;
mod visitor;

pub use files::{ConfigFiles, Entry, FileError, FileReport, Report, format_files, on_large_stack};
pub use formatting::{FormatError, Formatted, Warning, format_text};
