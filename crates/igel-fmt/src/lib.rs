//! A formatter of Rust source code.

mod attr;
mod chains;
mod closures;
mod comment;
pub mod config;
mod expr;
mod formatting;
mod header;
mod imports;
mod items;
mod lists;
mod macro_args;
mod macros;
mod matches;
mod missed_spans;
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

pub use formatting::{FormatError, Formatted, Warning, format_text};
