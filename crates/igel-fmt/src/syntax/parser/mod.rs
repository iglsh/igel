//! Tokens to syntax tree, by the grammar and with the spans of rustc's parser.
//!
//! Whatever rustc reports as an error is an error here as well, even where rustc can go on: the
//! formatter must not touch code it does not understand.

mod attr;
mod expr;
mod generics;
mod item;
mod pat;
mod path;
mod stmt;
mod ty;

use std::mem::discriminant;
use std::rc::Rc;

pub use self::path::PathStyle;
use super::ast::*;
use super::stream::{TokenBuf, TokenStream};
use super::symbol::Edition;
use super::token::{Lit, LitKind, Token, TokenKind};
use super::{PResult, SyntaxError};

/// What an expression may not contain, or may contain only here.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Restrictions(u8);

impl Restrictions {
    const NONE: Restrictions = Restrictions(0);
    /// A statement: `match x {} - 1` is two of them.
    const STMT_EXPR: Restrictions = Restrictions(1);
    const NO_STRUCT_LITERAL: Restrictions = Restrictions(2);
    const ALLOW_LET: Restrictions = Restrictions(4);

    fn contains(self, r: Restrictions) -> bool {
        self.0 & r.0 != 0
    }

    fn without(self, r: Restrictions) -> Restrictions {
        Restrictions(self.0 & !r.0)
    }

    fn and(self, r: Restrictions) -> Restrictions {
        Restrictions(self.0 & r.0)
    }

    fn or(self, r: Restrictions) -> Restrictions {
        Restrictions(self.0 | r.0)
    }
}

/// Cheap to clone, which is how to try something out.
#[derive(Clone)]
pub struct Parser {
    buf: Rc<TokenBuf>,
    /// Index of `token` in the buffer.
    pos: usize,
    end: usize,
    /// The current token; the rest of it if its first character is already used up.
    pub token: Token,
    pub prev_token: Token,
    restrictions: Restrictions,
}

impl Parser {
    /// A parser of a whole file.
    pub fn new(buf: Rc<TokenBuf>) -> Parser {
        let end = buf.tokens.len() - 1;
        Parser::of_stream(&TokenStream { buf, start: 0, end })
    }

    /// A parser of the arguments of a macro.
    pub fn of_stream(stream: &TokenStream) -> Parser {
        let mut parser = Parser {
            buf: stream.buf.clone(),
            pos: stream.start,
            end: stream.end,
            token: super::stream::EOF,
            prev_token: super::stream::EOF,
            restrictions: Restrictions::NONE,
        };
        parser.token = parser.nth(0);
        parser
    }

    #[inline]
    fn nth(&self, ahead: usize) -> Token {
        let i = self.pos + ahead;
        if i < self.end {
            self.buf.tokens[i]
        } else {
            Token::new(TokenKind::Eof, self.token.span)
        }
    }

    fn edition(&self) -> Edition {
        self.buf.edition
    }

    fn at_least_2018(&self) -> bool {
        self.edition() >= Edition::Edition2018
    }

    pub fn bump(&mut self) {
        self.prev_token = self.token;
        self.pos += 1;
        self.token = self.nth(0);
    }

    /// The token `n` after the current one.
    pub fn look_ahead<R>(&self, n: usize, f: impl FnOnce(&Token) -> R) -> R {
        if n == 0 {
            f(&self.token)
        } else {
            f(&self.nth(n))
        }
    }

    fn error<T>(&self, message: impl Into<String>) -> PResult<T> {
        self.error_at(message, self.token.span)
    }

    fn error_at<T>(&self, message: impl Into<String>, span: Span) -> PResult<T> {
        Err(SyntaxError::new(message, span))
    }

    fn unexpected<T>(&self, expected: &str) -> PResult<T> {
        let found = match self.token.kind {
            TokenKind::Eof => "the end".to_string(),
            _ => format!("`{}`", self.buf.text(self.token.span)),
        };
        self.error(format!("expected {expected}, found {found}"))
    }

    /// `kind` is one that is always written the same way.
    #[inline]
    pub fn check(&self, kind: TokenKind) -> bool {
        discriminant(&self.token.kind) == discriminant(&kind)
    }

    #[inline]
    pub fn eat(&mut self, kind: TokenKind) -> bool {
        let is_present = self.check(kind);
        if is_present {
            self.bump();
        }
        is_present
    }

    pub fn expect(&mut self, kind: TokenKind) -> PResult<()> {
        if self.eat(kind) {
            Ok(())
        } else {
            self.unexpected(token_text(kind))
        }
    }

    /// Eats `kind`, also if it is only the first character of the token.
    fn break_and_eat(&mut self, kind: TokenKind) -> bool {
        if self.eat(kind) {
            return true;
        }
        match self.token.kind.split() {
            Some((first, second)) if first == kind => {
                let span = self.token.span;
                let middle = span.lo() + super::span::BytePos(1);
                self.prev_token = Token::new(first, span.with_hi(middle));
                self.token = Token::new(second, span.with_lo(middle));
                true
            }
            _ => false,
        }
    }

    fn expect_broken(&mut self, kind: TokenKind) -> PResult<()> {
        if self.break_and_eat(kind) {
            Ok(())
        } else {
            self.unexpected(token_text(kind))
        }
    }

    fn eat_lt(&mut self) -> bool {
        self.break_and_eat(TokenKind::Lt)
    }

    fn expect_lt(&mut self) -> PResult<()> {
        self.expect_broken(TokenKind::Lt)
    }

    fn expect_gt(&mut self) -> PResult<()> {
        self.expect_broken(TokenKind::Gt)
    }

    fn eat_plus(&mut self) -> bool {
        self.break_and_eat(TokenKind::Plus)
    }

    fn check_keyword(&self, kw: Symbol) -> bool {
        self.token.is_keyword(kw)
    }

    pub fn eat_keyword(&mut self, kw: Symbol) -> bool {
        let is_present = self.check_keyword(kw);
        if is_present {
            self.bump();
        }
        is_present
    }

    fn expect_keyword(&mut self, kw: Symbol) -> PResult<()> {
        if self.eat_keyword(kw) {
            Ok(())
        } else {
            self.unexpected(&format!("`{kw}`"))
        }
    }

    fn is_keyword_ahead(&self, n: usize, kws: &[Symbol]) -> bool {
        self.look_ahead(n, |t| kws.iter().any(|kw| t.is_keyword(*kw)))
    }

    fn is_kw_followed_by_ident(&self, kw: Symbol) -> bool {
        self.check_keyword(kw) && self.look_ahead(1, |t| t.is_non_reserved_ident(self.edition()))
    }

    fn expect_semi(&mut self) -> PResult<()> {
        self.expect(TokenKind::Semi)
    }

    pub fn parse_ident(&mut self) -> PResult<Ident> {
        match self.token.ident() {
            Some(ident) if !self.token.is_reserved_ident(self.edition()) => {
                self.bump();
                Ok(ident)
            }
            _ => self.unexpected("identifier"),
        }
    }

    fn parse_ident_or_underscore(&mut self) -> PResult<Ident> {
        if self.eat_keyword(kw::Underscore) {
            Ok(Ident::new(kw::Underscore, self.prev_token.span))
        } else {
            self.parse_ident()
        }
    }

    /// `as name`
    fn parse_rename(&mut self) -> PResult<Option<Ident>> {
        if self.eat_keyword(kw::As) {
            self.parse_ident_or_underscore().map(Some)
        } else {
            Ok(None)
        }
    }

    /// The name of a field, which is a number in a tuple struct.
    fn parse_field_name(&mut self) -> PResult<Ident> {
        if let TokenKind::Literal(Lit {
            kind: LitKind::Integer,
            symbol,
            suffix: None,
        }) = self.token.kind
        {
            self.bump();
            Ok(Ident::new(symbol, self.prev_token.span))
        } else {
            self.parse_ident()
        }
    }

    fn eat_lifetime(&mut self) -> Option<Lifetime> {
        let ident = self.token.lifetime()?;
        self.bump();
        Some(Lifetime { ident })
    }

    /// Items separated by commas up to `close`, which is eaten. Also returns whether there is a
    /// comma at the end.
    fn parse_comma_seq_to_end<T>(
        &mut self,
        close: TokenKind,
        mut parse: impl FnMut(&mut Self) -> PResult<T>,
    ) -> PResult<(Vec<T>, bool)> {
        let mut items = Vec::new();
        let mut trailing = false;
        while !self.eat(close) {
            if !items.is_empty() && !trailing {
                return self.unexpected(&format!("`,` or {}", token_text(close)));
            }
            items.push(parse(self)?);
            trailing = self.eat(TokenKind::Comma);
        }
        Ok((items, trailing))
    }

    fn parse_paren_comma_seq<T>(
        &mut self,
        parse: impl FnMut(&mut Self) -> PResult<T>,
    ) -> PResult<(Vec<T>, bool)> {
        self.expect(TokenKind::OpenParen)?;
        self.parse_comma_seq_to_end(TokenKind::CloseParen, parse)
    }

    pub fn parse_mutability(&mut self) -> Mutability {
        if self.eat_keyword(kw::Mut) {
            Mutability::Mut
        } else {
            Mutability::Not
        }
    }

    /// `mut`, `pin mut`, `pin const` or nothing.
    fn parse_pin_and_mut(&mut self) -> (Pinnedness, Mutability) {
        if self.check_keyword(kw::Pin) && self.look_ahead(1, Token::is_mutability) {
            self.bump();
            let mutbl = self.parse_mutability();
            if mutbl == Mutability::Not {
                self.bump();
            }
            (Pinnedness::Pinned, mutbl)
        } else {
            (Pinnedness::Not, self.parse_mutability())
        }
    }

    fn parse_const_closure_or_item(&mut self, is_closure: bool) -> Const {
        if self.check_const_closure() == is_closure
            && self.look_ahead(1, |t| *t != TokenKind::OpenBrace)
            && self.eat_keyword(kw::Const)
        {
            Const::Yes(self.prev_token.span)
        } else {
            Const::No
        }
    }

    fn parse_constness(&mut self) -> Const {
        self.parse_const_closure_or_item(false)
    }

    fn check_const_closure(&self) -> bool {
        self.check_keyword(kw::Const)
            && self.look_ahead(1, |t| {
                matches!(t.kind, TokenKind::Or | TokenKind::OrOr)
                    || t.is_keyword(kw::Move)
                    || t.is_keyword(kw::Use)
                    || t.is_keyword(kw::Static)
            })
    }

    /// `const {`
    fn check_inline_const(&self, n: usize) -> bool {
        self.is_keyword_ahead(n, &[kw::Const])
            && self.look_ahead(n + 1, |t| *t == TokenKind::OpenBrace)
    }

    fn parse_safety(&mut self) -> Safety {
        if self.eat_keyword(kw::Unsafe) {
            Safety::Unsafe(self.prev_token.span)
        } else if self.eat_keyword(kw::Safe) {
            Safety::Safe(self.prev_token.span)
        } else {
            Safety::Default
        }
    }

    /// `async`, `gen` or `async gen`.
    fn parse_coroutine_marker(&mut self) -> Option<CoroutineMarker> {
        let lo = self.token.span;
        let is_2024 = self.edition() >= Edition::Edition2024;
        let kind = if self.at_least_2018() && self.eat_keyword(kw::Async) {
            if is_2024 && self.eat_keyword(kw::Gen) {
                CoroutineKind::AsyncGen
            } else {
                CoroutineKind::Async
            }
        } else if is_2024 && self.eat_keyword(kw::Gen) {
            CoroutineKind::Gen
        } else {
            return None;
        };
        let span = lo.to(self.prev_token.span);
        Some(CoroutineMarker { kind, span })
    }

    fn is_string_literal_ahead(&self, n: usize) -> bool {
        self.look_ahead(n, |t| {
            matches!(
                t.kind,
                TokenKind::Literal(Lit {
                    kind: LitKind::Str | LitKind::StrRaw(_),
                    ..
                })
            )
        })
    }

    fn parse_abi(&mut self) -> Option<StrLit> {
        if !self.is_string_literal_ahead(0) {
            return None;
        }
        let span = self.token.span;
        let text = self.buf.text(span);
        let text = text.trim_start_matches('r').trim_matches('#');
        let symbol_unescaped = Symbol::intern(text.trim_matches('"'));
        self.bump();
        Some(StrLit {
            symbol_unescaped,
            span,
        })
    }

    fn parse_extern(&mut self) -> Extern {
        if !self.eat_keyword(kw::Extern) {
            return Extern::None;
        }
        let span = self.prev_token.span;
        let abi = self.parse_abi();
        Extern::from_abi(abi, span.to(self.prev_token.span))
    }

    /// The arguments of a macro with their delimiters.
    pub fn parse_delim_args(&mut self) -> PResult<Box<DelimArgs>> {
        let Some(delim) = self.token.kind.open_delim() else {
            return self.unexpected("one of `(`, `[`, or `{`");
        };
        let open = self.token.span;
        let tokens = self.skip_delimited();
        Ok(Box::new(DelimArgs {
            dspan: DelimSpan {
                open,
                close: self.prev_token.span,
            },
            delim,
            tokens,
        }))
    }

    /// Goes past the closing delimiter of the current opening one.
    fn skip_delimited(&mut self) -> TokenStream {
        let start = self.pos + 1;
        let end = self.buf.closing[self.pos] as usize;
        self.pos = end;
        self.token = self.buf.tokens[end];
        self.bump();
        TokenStream {
            buf: self.buf.clone(),
            start,
            end,
        }
    }

    /// Whether this is an identifier that is not a keyword, or the start of a path otherwise.
    fn check_path(&self) -> bool {
        self.token.is_path_start(self.edition())
    }

    fn check_type(&self) -> bool {
        self.token.can_begin_type(self.edition())
    }

    fn can_begin_expr(&self) -> bool {
        self.token.can_begin_expr(self.edition())
    }

    pub fn parse_visibility(&mut self) -> PResult<Visibility> {
        if !self.eat_keyword(kw::Pub) {
            return Ok(Visibility {
                span: self.token.span.shrink_to_lo(),
                kind: VisibilityKind::Inherited,
            });
        }
        let lo = self.prev_token.span;
        let kind = match self.parse_restriction()? {
            Some((path, shorthand)) => VisibilityKind::Restricted { path, shorthand },
            None => VisibilityKind::Public,
        };
        let span = lo.to(self.prev_token.span);
        Ok(Visibility { span, kind })
    }

    /// `(crate)`, `(self)`, `(super)` or `(in path)`
    fn parse_restriction(&mut self) -> PResult<Option<(Box<Path>, bool)>> {
        if !self.check(TokenKind::OpenParen) {
            return Ok(None);
        }
        let shorthand = if self.is_keyword_ahead(1, &[kw::In]) {
            self.bump();
            false
        } else if self.is_keyword_ahead(1, &[kw::Crate, kw::Super, kw::SelfLower])
            && self.look_ahead(2, |t| *t == TokenKind::CloseParen)
        {
            true
        } else {
            return Ok(None);
        };
        self.bump();
        let path = self.parse_path(PathStyle::Mod)?;
        self.expect(TokenKind::CloseParen)?;
        Ok(Some((Box::new(path), shorthand)))
    }

    /// `impl(in path)`, `mut(in path)`
    fn parse_keyword_restriction(&mut self, kw: Symbol) -> PResult<Restriction> {
        if !(self.check_keyword(kw) && self.look_ahead(1, |t| *t == TokenKind::OpenParen)) {
            return Ok(Restriction {
                kind: RestrictionKind::Unrestricted,
                span: self.token.span.shrink_to_lo(),
            });
        }
        self.bump();
        let lo = self.prev_token.span;
        match self.parse_restriction()? {
            Some((path, shorthand)) => Ok(Restriction {
                kind: RestrictionKind::Restricted { path, shorthand },
                span: lo.to(self.prev_token.span),
            }),
            None => self.unexpected("a restriction"),
        }
    }

    /// `builtin # name(..)`
    fn eat_builtin_syntax(&mut self) -> PResult<Option<Box<DelimArgs>>> {
        if !(self.check_keyword(kw::Builtin) && self.look_ahead(1, |t| *t == TokenKind::Pound)) {
            return Ok(None);
        }
        self.bump();
        self.bump();
        self.parse_ident()?;
        self.parse_delim_args().map(Some)
    }
}

fn token_text(kind: TokenKind) -> &'static str {
    match kind {
        TokenKind::Eq => "`=`",
        TokenKind::Lt => "`<`",
        TokenKind::Gt => "`>`",
        TokenKind::And => "`&`",
        TokenKind::Or => "`|`",
        TokenKind::Bang => "`!`",
        TokenKind::Comma => "`,`",
        TokenKind::Semi => "`;`",
        TokenKind::Colon => "`:`",
        TokenKind::PathSep => "`::`",
        TokenKind::FatArrow => "`=>`",
        TokenKind::OpenParen => "`(`",
        TokenKind::CloseParen => "`)`",
        TokenKind::OpenBrace => "`{`",
        TokenKind::CloseBrace => "`}`",
        TokenKind::OpenBracket => "`[`",
        TokenKind::CloseBracket => "`]`",
        TokenKind::Eof => "the end",
        _ => "another token",
    }
}
