//! Token streams: ranges of a lexed file.

use std::cell::RefCell;
use std::rc::Rc;

use super::span::{DUMMY_SP, Span};
use super::symbol::Edition;
use super::token::{Delimiter, Token, TokenKind};

/// A lexed file.
#[derive(Debug)]
pub struct TokenBuf {
    pub src: Rc<str>,
    pub edition: Edition,
    pub tokens: Vec<Token>,
    /// For each opening delimiter the index of the closing one, 0 for all other tokens.
    pub closing: Vec<u32>,
}

thread_local! {
    /// The memory of tokens no longer in use, as each file needs about as much of it.
    static SPARE: RefCell<Vec<(Vec<Token>, Vec<u32>)>> = const { RefCell::new(Vec::new()) };
}

/// The number of files, or pieces of code, a thread works on at the same time.
const MAX_SPARE: usize = 3;

/// Empty vectors for the tokens of `len` bytes of source.
pub(super) fn empty_tokens(len: usize) -> (Vec<Token>, Vec<u32>) {
    let spare = SPARE.with_borrow_mut(Vec::pop);
    let (mut tokens, mut closing) = spare.unwrap_or_default();
    tokens.reserve(len / 4);
    closing.reserve(len / 4);
    (tokens, closing)
}

impl Drop for TokenBuf {
    fn drop(&mut self) {
        let mut tokens = std::mem::take(&mut self.tokens);
        let mut closing = std::mem::take(&mut self.closing);
        tokens.clear();
        closing.clear();
        // Fails when the thread ends.
        let _ = SPARE.try_with(|spare| {
            let mut spare = spare.borrow_mut();
            if spare.len() < MAX_SPARE {
                spare.push((tokens, closing));
            }
        });
    }
}

impl TokenBuf {
    pub fn text(&self, span: Span) -> &str {
        &self.src[span.lo().to_usize()..span.hi().to_usize()]
    }
}

#[derive(Clone)]
pub struct TokenStream {
    pub buf: Rc<TokenBuf>,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct DelimSpan {
    pub open: Span,
    pub close: Span,
}

impl DelimSpan {
    pub fn entire(self) -> Span {
        self.open.to(self.close)
    }
}

#[derive(Clone, Debug)]
pub enum TokenTree {
    Token(Token),
    Delimited(DelimSpan, Delimiter, TokenStream),
}

impl TokenTree {
    pub fn span(&self) -> Span {
        match self {
            TokenTree::Token(t) => t.span,
            TokenTree::Delimited(span, ..) => span.entire(),
        }
    }
}

impl std::fmt::Debug for TokenStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tokens {}..{}", self.start, self.end)
    }
}

impl TokenStream {
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub fn iter(&self) -> TokenTrees {
        TokenTrees(self.clone())
    }
}

#[derive(Clone)]
pub struct TokenTrees(TokenStream);

impl TokenTrees {
    pub fn peek(&self) -> Option<TokenTree> {
        self.clone().next()
    }

    /// What is left.
    pub fn rest(&self) -> TokenStream {
        self.0.clone()
    }

    /// What was taken since `rest` was `before`.
    pub fn taken_since(&self, before: TokenStream) -> TokenStream {
        TokenStream {
            end: self.0.start,
            ..before
        }
    }
}

impl Iterator for TokenTrees {
    type Item = TokenTree;

    fn next(&mut self) -> Option<TokenTree> {
        let TokenStream { buf, start, end } = &mut self.0;
        if *start >= *end {
            return None;
        }
        let token = buf.tokens[*start];
        let Some(delim) = token.kind.open_delim() else {
            *start += 1;
            return Some(TokenTree::Token(token));
        };
        let close = buf.closing[*start] as usize;
        let inner = TokenStream {
            buf: buf.clone(),
            start: *start + 1,
            end: close,
        };
        let span = DelimSpan {
            open: token.span,
            close: buf.tokens[close].span,
        };
        *start = close + 1;
        Some(TokenTree::Delimited(span, delim, inner))
    }
}

pub const EOF: Token = Token {
    kind: TokenKind::Eof,
    span: DUMMY_SP,
};
