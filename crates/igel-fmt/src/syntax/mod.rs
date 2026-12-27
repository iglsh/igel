//! Lexer, syntax tree and parser.
//!
//! The tree has the shape of rustc's `rustc_ast`, so that the layout code (which follows
//! rustfmt's) can rely on the same spans. Comments and whitespace are not in the tree: every
//! node has its place in the source, and what lies between nodes is read from there.

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod pretty;
pub mod span;
pub mod stream;
pub mod symbol;
pub mod token;

use span::Span;

/// The source is not Rust, or not of the edition it was read as.
#[derive(Clone, Debug)]
pub struct SyntaxError {
    pub message: String,
    pub span: Span,
}

pub type PResult<T> = Result<T, SyntaxError>;

impl SyntaxError {
    pub fn new(message: impl Into<String>, span: Span) -> SyntaxError {
        SyntaxError {
            message: message.into(),
            span,
        }
    }
}
