use super::ast::AttrStyle;
use super::span::Span;
use super::symbol::{Edition, Ident, Symbol, kw};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommentKind {
    Line,
    Block,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Delimiter {
    Parenthesis,
    Brace,
    Bracket,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LitKind {
    Bool,
    Byte,
    Char,
    Integer,
    Float,
    Str,
    StrRaw(u8),
    ByteStr,
    ByteStrRaw(u8),
    CStr,
    CStrRaw(u8),
}

/// `symbol` is the text of numbers and `bool`s; for all others it is empty.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Lit {
    pub kind: LitKind,
    pub symbol: Symbol,
    pub suffix: Option<Symbol>,
}

impl Lit {
    /// Only numbers can have a suffix there.
    pub fn is_allowed_in_attribute(&self) -> bool {
        self.suffix.is_none() || matches!(self.kind, LitKind::Integer | LitKind::Float)
    }

    /// `1.0`, `1f32`
    pub fn is_semantic_float(&self) -> bool {
        match self.kind {
            LitKind::Float => true,
            LitKind::Integer => self
                .suffix
                .is_some_and(|s| matches!(s.as_str(), "f16" | "f32" | "f64" | "f128")),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TokenKind {
    Eq,
    Lt,
    Le,
    EqEq,
    Ne,
    Ge,
    Gt,
    AndAnd,
    OrOr,
    Bang,
    Tilde,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    And,
    Or,
    Shl,
    Shr,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    CaretEq,
    AndEq,
    OrEq,
    ShlEq,
    ShrEq,
    At,
    Dot,
    DotDot,
    DotDotDot,
    DotDotEq,
    Comma,
    Semi,
    Colon,
    PathSep,
    RArrow,
    LArrow,
    FatArrow,
    Pound,
    Dollar,
    Question,
    OpenParen,
    CloseParen,
    OpenBrace,
    CloseBrace,
    OpenBracket,
    CloseBracket,
    Literal(Lit),
    /// The name, and whether it is raw.
    Ident(Symbol, bool),
    /// The name with its `'`, and whether it is raw.
    Lifetime(Symbol, bool),
    DocComment(CommentKind, AttrStyle),
    Eof,
}

impl TokenKind {
    pub fn open_delim(self) -> Option<Delimiter> {
        Some(match self {
            TokenKind::OpenParen => Delimiter::Parenthesis,
            TokenKind::OpenBrace => Delimiter::Brace,
            TokenKind::OpenBracket => Delimiter::Bracket,
            _ => return None,
        })
    }

    pub fn close_delim(self) -> Option<Delimiter> {
        Some(match self {
            TokenKind::CloseParen => Delimiter::Parenthesis,
            TokenKind::CloseBrace => Delimiter::Brace,
            TokenKind::CloseBracket => Delimiter::Bracket,
            _ => return None,
        })
    }

    /// The two tokens a glued one consists of, the first being one character long.
    pub fn split(self) -> Option<(TokenKind, TokenKind)> {
        use TokenKind::*;
        Some(match self {
            Le => (Lt, Eq),
            Ge => (Gt, Eq),
            AndAnd => (And, And),
            OrOr => (Or, Or),
            Shl => (Lt, Lt),
            Shr => (Gt, Gt),
            PlusEq => (Plus, Eq),
            AndEq => (And, Eq),
            OrEq => (Or, Eq),
            ShlEq => (Lt, Le),
            ShrEq => (Gt, Ge),
            LArrow => (Lt, Minus),
            _ => return None,
        })
    }

    pub fn should_end_const_arg(self) -> bool {
        use TokenKind::*;
        matches!(self, Gt | Ge | Shr | ShrEq)
    }
}

impl Delimiter {
    pub fn as_open_token_kind(self) -> TokenKind {
        match self {
            Delimiter::Parenthesis => TokenKind::OpenParen,
            Delimiter::Brace => TokenKind::OpenBrace,
            Delimiter::Bracket => TokenKind::OpenBracket,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl PartialEq<TokenKind> for Token {
    fn eq(&self, rhs: &TokenKind) -> bool {
        self.kind == *rhs
    }
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Token {
        Token { kind, span }
    }

    pub fn ident(&self) -> Option<Ident> {
        match self.kind {
            TokenKind::Ident(name, raw) => Some(Ident {
                name,
                span: self.span,
                raw,
            }),
            _ => None,
        }
    }

    pub fn lifetime(&self) -> Option<Ident> {
        match self.kind {
            TokenKind::Lifetime(name, raw) => Some(Ident {
                name,
                span: self.span,
                raw,
            }),
            _ => None,
        }
    }

    pub fn is_ident(&self) -> bool {
        matches!(self.kind, TokenKind::Ident(..))
    }

    pub fn is_lifetime(&self) -> bool {
        matches!(self.kind, TokenKind::Lifetime(..))
    }

    pub fn non_raw_name(&self) -> Option<Symbol> {
        match self.kind {
            TokenKind::Ident(name, false) => Some(name),
            _ => None,
        }
    }

    pub fn is_keyword(&self, kw: Symbol) -> bool {
        self.non_raw_name() == Some(kw)
    }

    pub fn is_reserved_ident(&self, edition: Edition) -> bool {
        self.non_raw_name().is_some_and(|n| n.is_reserved(edition))
    }

    pub fn is_non_reserved_ident(&self, edition: Edition) -> bool {
        self.is_ident() && !self.is_reserved_ident(edition)
    }

    pub fn is_path_segment_keyword(&self) -> bool {
        self.non_raw_name()
            .is_some_and(Symbol::is_path_segment_keyword)
    }

    pub fn is_bool_lit(&self) -> bool {
        self.non_raw_name().is_some_and(Symbol::is_bool_lit)
    }

    pub fn is_literal(&self) -> bool {
        matches!(self.kind, TokenKind::Literal(..))
    }

    pub fn is_like_plus(&self) -> bool {
        matches!(self.kind, TokenKind::Plus | TokenKind::PlusEq)
    }

    pub fn is_mutability(&self) -> bool {
        self.is_keyword(kw::Mut) || self.is_keyword(kw::Const)
    }

    pub fn is_qpath_start(&self) -> bool {
        matches!(self.kind, TokenKind::Lt | TokenKind::Shl)
    }

    pub fn is_path_start(&self, edition: Edition) -> bool {
        self.kind == TokenKind::PathSep
            || self.is_qpath_start()
            || self.is_path_segment_keyword()
            || self.is_non_reserved_ident(edition)
    }

    pub fn is_range_separator(&self) -> bool {
        matches!(
            self.kind,
            TokenKind::DotDot | TokenKind::DotDotDot | TokenKind::DotDotEq
        )
    }

    pub fn can_begin_expr(&self, edition: Edition) -> bool {
        use TokenKind::*;
        match self.kind {
            Ident(name, raw) => {
                raw || !name.is_reserved(edition)
                    || name.is_path_segment_keyword()
                    || matches!(
                        name,
                        kw::Async
                            | kw::Do
                            | kw::Box
                            | kw::Break
                            | kw::Const
                            | kw::Continue
                            | kw::False
                            | kw::For
                            | kw::Gen
                            | kw::If
                            | kw::Let
                            | kw::Loop
                            | kw::Match
                            | kw::Move
                            | kw::Return
                            | kw::True
                            | kw::Try
                            | kw::Unsafe
                            | kw::While
                            | kw::Yield
                            | kw::Static
                            | kw::Become
                            | kw::Use
                    )
            }
            OpenParen | OpenBrace | OpenBracket | Literal(..) | Bang | Minus | Star | Or | OrOr
            | And | AndAnd | DotDot | DotDotDot | DotDotEq | Lt | Shl | PathSep | Lifetime(..)
            | Pound => true,
            _ => false,
        }
    }

    pub fn can_begin_type(&self, edition: Edition) -> bool {
        use TokenKind::*;
        match self.kind {
            Ident(name, raw) => {
                raw || !name.is_reserved(edition)
                    || name.is_path_segment_keyword()
                    || matches!(
                        name,
                        kw::Underscore
                            | kw::For
                            | kw::Impl
                            | kw::Fn
                            | kw::Unsafe
                            | kw::Extern
                            | kw::Typeof
                            | kw::Dyn
                    )
            }
            OpenParen | OpenBracket | Bang | Star | And | AndAnd | Question | Lifetime(..) | Lt
            | Shl | PathSep => true,
            _ => false,
        }
    }

    pub fn can_begin_pattern(&self) -> bool {
        use TokenKind::*;
        matches!(
            self.kind,
            Ident(..)
                | OpenParen
                | OpenBracket
                | And
                | Minus
                | AndAnd
                | Literal(_)
                | DotDot
                | DotDotDot
                | PathSep
                | Lt
                | Shl
        )
    }

    pub fn can_begin_const_arg(&self) -> bool {
        use TokenKind::*;
        matches!(self.kind, OpenBrace | Literal(..) | Minus) || self.is_bool_lit()
    }
}
