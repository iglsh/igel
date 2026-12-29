//! Source text to tokens. What lies between two tokens is whitespace and comments, so that
//! tokens and source together lose nothing.

use std::rc::Rc;

use memchr::{memchr, memchr2};
use unicode_ident::{is_xid_continue, is_xid_start};

use super::ast::AttrStyle;
use super::span::{BytePos, Span};
use super::stream::{TokenBuf, empty_tokens};
use super::symbol::{Edition, Symbol};
use super::token::{CommentKind, Lit, LitKind, Token, TokenKind};
use super::{PResult, SyntaxError};

/// Reads all tokens of `src`, the last one being `Eof`.
pub fn lex(src: Rc<str>, edition: Edition) -> PResult<TokenBuf> {
    match lex_until_error(src, edition) {
        (_, Some(error)) => Err(error),
        (tokens, None) => Ok(tokens),
    }
}

/// The tokens before the first error, and the error. Delimiters without a partner are an error
/// too, but don't end the tokens.
pub(crate) fn lex_until_error(src: Rc<str>, edition: Edition) -> (TokenBuf, Option<SyntaxError>) {
    let mut error = None;
    let mut lexer = Lexer {
        src: &src,
        bytes: src.as_bytes(),
        pos: 0,
        edition,
    };
    let (mut tokens, mut closing) = empty_tokens(src.len());
    let mut open: Vec<usize> = Vec::new();
    let mut pairs = Vec::with_capacity(src.len() / 32);
    let start = if u32::try_from(src.len()).is_err() {
        Err(SyntaxError::new("the file is too large", Span::default()))
    } else {
        prologue_len(&src)
    };
    let mut next = start.and_then(|pos| {
        lexer.pos = pos;
        lexer.next_token()
    });
    loop {
        let token = match next {
            Ok(token) => token,
            Err(e) => {
                error.get_or_insert(e);
                Token::new(TokenKind::Eof, Span::default())
            }
        };
        match token.kind {
            TokenKind::OpenParen | TokenKind::OpenBrace | TokenKind::OpenBracket => {
                open.push(tokens.len());
            }
            TokenKind::CloseParen | TokenKind::CloseBrace | TokenKind::CloseBracket => {
                match open.pop() {
                    Some(i) if tokens_delim(&tokens, i) == token.kind.close_delim() => {
                        pairs.push((i, tokens.len() as u32));
                    }
                    _ => {
                        let e = SyntaxError::new("unexpected closing delimiter", token.span);
                        error.get_or_insert(e);
                    }
                }
            }
            _ => {}
        }
        tokens.push(token);
        if matches!(token.kind, TokenKind::Eof) {
            break;
        }
        next = lexer.next_token();
    }
    closing.resize(tokens.len(), 0);
    for (open, close) in pairs {
        closing[open] = close;
    }
    if let Some(i) = open.pop() {
        let span = tokens[i].span;
        error.get_or_insert(SyntaxError::new("this delimiter is never closed", span));
    }
    let tokens = TokenBuf {
        src,
        edition,
        tokens,
        closing,
    };
    (tokens, error)
}

fn tokens_delim(tokens: &[Token], i: usize) -> Option<super::token::Delimiter> {
    tokens[i].kind.open_delim()
}

/// The length of what may stand before the first token: a shebang line and a frontmatter.
fn prologue_len(src: &str) -> PResult<usize> {
    let mut pos = shebang_len(src);
    let rest = &src[pos..];
    let blank = rest.len() - rest.trim_start_matches(is_whitespace).len();
    let start = pos + blank;
    if src[start..].starts_with("---") && (start == 0 || src[..start].ends_with('\n')) {
        let dashes = src[start..].bytes().take_while(|b| *b == b'-').count();
        let fence = format!("\n{}", "-".repeat(dashes));
        let after = start + dashes;
        let Some(end) = src[after..].find(&fence) else {
            let span = Span::new(BytePos::from_usize(start), BytePos::from_usize(after));
            return Err(SyntaxError::new("unclosed frontmatter", span));
        };
        let close = after + end + fence.len();
        pos = src[close..].find('\n').map_or(src.len(), |n| close + n);
    }
    Ok(pos)
}

/// `#!` begins a shebang unless it begins an inner attribute.
fn shebang_len(src: &str) -> usize {
    let Some(rest) = src.strip_prefix("#!") else {
        return 0;
    };
    let next = &rest[trivia_len(rest).unwrap_or(rest.len())..];
    if next.starts_with('[') {
        return 0;
    }
    src.find('\n').unwrap_or(src.len())
}

/// The length of the whitespace and the comments, other than doc comments, `text` begins with.
/// `None` if a comment is not closed.
pub fn trivia_len(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut pos = 0;
    loop {
        match bytes.get(pos) {
            Some(b' ' | b'\t'..=b'\r') => pos += 1,
            Some(b'/') if bytes.get(pos + 1) == Some(&b'/') => {
                if line_doc_style(&bytes[pos..]).is_some() {
                    return Some(pos);
                }
                pos = line_end(bytes, pos);
            }
            Some(b'/') if bytes.get(pos + 1) == Some(&b'*') => {
                if block_doc_style(&bytes[pos..]).is_some() {
                    return Some(pos);
                }
                pos += block_comment_len(&bytes[pos..])?;
            }
            Some(0x80..) => match text[pos..].chars().next() {
                Some(c) if is_whitespace(c) => pos += c.len_utf8(),
                _ => return Some(pos),
            },
            _ => return Some(pos),
        }
    }
}

fn line_end(bytes: &[u8], pos: usize) -> usize {
    memchr(b'\n', &bytes[pos..]).map_or(bytes.len(), |n| pos + n)
}

fn line_doc_style(comment: &[u8]) -> Option<AttrStyle> {
    match (comment.get(2), comment.get(3)) {
        (Some(b'!'), _) => Some(AttrStyle::Inner),
        (Some(b'/'), next) if next != Some(&b'/') => Some(AttrStyle::Outer),
        _ => None,
    }
}

fn block_doc_style(comment: &[u8]) -> Option<AttrStyle> {
    match (comment.get(2), comment.get(3)) {
        (Some(b'!'), _) => Some(AttrStyle::Inner),
        (Some(b'*'), next) if !matches!(next, Some(b'*' | b'/')) => Some(AttrStyle::Outer),
        _ => None,
    }
}

/// Block comments nest.
fn block_comment_len(bytes: &[u8]) -> Option<usize> {
    let mut depth = 1;
    let mut i = 2;
    while depth > 0 {
        match (bytes.get(i)?, bytes.get(i + 1)) {
            (b'/', Some(b'*')) => {
                depth += 1;
                i += 2;
            }
            (b'*', Some(b'/')) => {
                depth -= 1;
                i += 2;
            }
            _ => i += 1,
        }
    }
    Some(i)
}

/// `Pattern_White_Space`
pub fn is_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{9}'..='\u{D}' | ' ' | '\u{85}' | '\u{200E}' | '\u{200F}' | '\u{2028}' | '\u{2029}'
    )
}

pub fn is_id_start(c: char) -> bool {
    c == '_' || is_xid_start(c)
}

pub fn is_id_continue(c: char) -> bool {
    is_xid_continue(c)
}

/// The ASCII characters a name can have after the first.
const IS_IN_NAME: [bool; 256] = {
    let mut table = [false; 256];
    let mut i = 0;
    while i < 128 {
        table[i] = (i as u8).is_ascii_alphanumeric() || i as u8 == b'_';
        i += 1;
    }
    table
};

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    edition: Edition,
}

impl Lexer<'_> {
    fn byte(&self, ahead: usize) -> u8 {
        self.bytes.get(self.pos + ahead).copied().unwrap_or(0)
    }

    fn char_at(&self, pos: usize) -> Option<char> {
        self.src[pos..].chars().next()
    }

    fn starts_ident(&self, pos: usize) -> bool {
        self.char_at(pos).is_some_and(is_id_start)
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(BytePos::from_usize(start), BytePos::from_usize(self.pos))
    }

    fn error<T>(&self, message: &str, start: usize) -> PResult<T> {
        let end = self.pos.max(start).min(self.src.len());
        Err(SyntaxError::new(
            message,
            Span::new(BytePos::from_usize(start), BytePos::from_usize(end)),
        ))
    }

    #[inline]
    fn next_token(&mut self) -> PResult<Token> {
        self.skip_spaces();
        if let Some(b'/' | b'\t'..=b'\r' | 0x80..) = self.bytes.get(self.pos) {
            match trivia_len(&self.src[self.pos..]) {
                Some(n) => self.pos += n,
                None => return self.error("unterminated block comment", self.pos),
            }
        }
        let start = self.pos;
        let kind = self.token_kind()?;
        Ok(Token::new(kind, self.span_from(start)))
    }

    /// Mostly the one space between two tokens, or a newline and the indentation.
    #[inline]
    fn skip_spaces(&mut self) {
        const SPACES: u64 = u64::from_le_bytes([b' '; 8]);
        while let Some(b' ' | b'\n') = self.bytes.get(self.pos) {
            self.pos += 1;
            while let Some(next) = self.bytes[self.pos..].first_chunk::<8>() {
                let other = u64::from_le_bytes(*next) ^ SPACES;
                self.pos += other.trailing_zeros() as usize / 8;
                if other != 0 {
                    break;
                }
            }
        }
    }

    fn token_kind(&mut self) -> PResult<TokenKind> {
        use TokenKind::*;
        let start = self.pos;
        if start == self.bytes.len() {
            return Ok(Eof);
        }
        // The longer of two operators that start in the same way.
        let either = |byte: u8, longer: TokenKind, shorter: TokenKind| {
            if self.byte(1) == byte {
                (longer, 2)
            } else {
                (shorter, 1)
            }
        };
        let (kind, len) = match self.bytes[start] {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => return self.ident_or_prefixed(),
            b'0'..=b'9' => return self.number(),
            b'"' => {
                self.pos += 1;
                return self.string(LitKind::Str, start);
            }
            b'\'' => return self.lifetime_or_char(),
            b'(' => (OpenParen, 1),
            b')' => (CloseParen, 1),
            b'{' => (OpenBrace, 1),
            b'}' => (CloseBrace, 1),
            b'[' => (OpenBracket, 1),
            b']' => (CloseBracket, 1),
            b',' => (Comma, 1),
            b';' => (Semi, 1),
            b'$' => (Dollar, 1),
            b'?' => (Question, 1),
            b'@' => (At, 1),
            b'~' => (Tilde, 1),
            b'.' => match (self.byte(1), self.byte(2)) {
                (b'.', b'.') => (DotDotDot, 3),
                (b'.', b'=') => (DotDotEq, 3),
                (b'.', _) => (DotDot, 2),
                _ => (Dot, 1),
            },
            b':' => either(b':', PathSep, Colon),
            b'=' => match self.byte(1) {
                b'=' => (EqEq, 2),
                b'>' => (FatArrow, 2),
                _ => (Eq, 1),
            },
            b'&' => match self.byte(1) {
                b'&' => (AndAnd, 2),
                b'=' => (AndEq, 2),
                _ => (And, 1),
            },
            b'|' => match self.byte(1) {
                b'|' => (OrOr, 2),
                b'=' => (OrEq, 2),
                _ => (Or, 1),
            },
            b'-' => match self.byte(1) {
                b'>' => (RArrow, 2),
                b'=' => (MinusEq, 2),
                _ => (Minus, 1),
            },
            b'<' => match (self.byte(1), self.byte(2)) {
                (b'<', b'=') => (ShlEq, 3),
                (b'<', _) => (Shl, 2),
                (b'-', _) => (LArrow, 2),
                (b'=', _) => (Le, 2),
                _ => (Lt, 1),
            },
            b'>' => match (self.byte(1), self.byte(2)) {
                (b'>', b'=') => (ShrEq, 3),
                (b'>', _) => (Shr, 2),
                (b'=', _) => (Ge, 2),
                _ => (Gt, 1),
            },
            b'!' => either(b'=', Ne, Bang),
            b'+' => either(b'=', PlusEq, Plus),
            b'*' => either(b'=', StarEq, Star),
            b'%' => either(b'=', PercentEq, Percent),
            b'^' => either(b'=', CaretEq, Caret),
            b'/' => match self.byte(1) {
                b'/' => {
                    let style = line_doc_style(&self.bytes[start..]).unwrap_or(AttrStyle::Outer);
                    self.pos = line_end(self.bytes, start);
                    return Ok(DocComment(CommentKind::Line, style));
                }
                b'*' => {
                    let rest = &self.bytes[start..];
                    let style = block_doc_style(rest).unwrap_or(AttrStyle::Outer);
                    let Some(len) = block_comment_len(rest) else {
                        return self.error("unterminated block doc-comment", start);
                    };
                    self.pos += len;
                    return Ok(DocComment(CommentKind::Block, style));
                }
                b'=' => (SlashEq, 2),
                _ => (Slash, 1),
            },
            b'#' => {
                if matches!(self.byte(1), b'"' | b'#') && self.edition >= Edition::Edition2024 {
                    self.pos += 2;
                    return self.error("this token is reserved in the 2024 edition", start);
                }
                (Pound, 1)
            }
            _ if self.starts_ident(start) => return self.ident(),
            _ => {
                self.pos += self.char_at(start).map_or(1, char::len_utf8);
                return self.error("unknown start of token", start);
            }
        };
        self.pos += len;
        Ok(kind)
    }

    /// An identifier, or a literal that starts with a letter.
    fn ident_or_prefixed(&mut self) -> PResult<TokenKind> {
        let start = self.pos;
        let next = self.byte(1);
        if !matches!(next, b'\'' | b'"' | b'#' | b'r') {
            return self.ident();
        }
        let has_c_strings = self.edition >= Edition::Edition2021;
        let is_raw = matches!(self.byte(2), b'"' | b'#');
        match (self.bytes[start], next) {
            (b'b', b'\'') => {
                self.pos += 2;
                self.char_literal(LitKind::Byte, start)
            }
            (b'b', b'"') => {
                self.pos += 2;
                self.string(LitKind::ByteStr, start)
            }
            (b'b', b'r') if is_raw => {
                self.pos += 2;
                self.raw_string(LitKind::ByteStrRaw, start)
            }
            (b'c', b'"') if has_c_strings => {
                self.pos += 2;
                self.string(LitKind::CStr, start)
            }
            (b'c', b'r') if is_raw && has_c_strings => {
                self.pos += 2;
                self.raw_string(LitKind::CStrRaw, start)
            }
            (b'r', b'"') => {
                self.pos += 1;
                self.raw_string(LitKind::StrRaw, start)
            }
            (b'r', b'#') => {
                if self.starts_ident(start + 2) {
                    self.pos += 2;
                    let name = self.eat_ident();
                    return Ok(TokenKind::Ident(name, true));
                }
                self.pos += 1;
                self.raw_string(LitKind::StrRaw, start)
            }
            _ => self.ident(),
        }
    }

    fn skip_id_continue(&mut self) {
        loop {
            let rest = &self.bytes[self.pos..];
            let ascii = rest.iter().position(|b| !IS_IN_NAME[*b as usize]);
            self.pos += ascii.unwrap_or(rest.len());
            match self.bytes.get(self.pos) {
                Some(0x80..) => match self.char_at(self.pos) {
                    Some(c) if is_id_continue(c) => self.pos += c.len_utf8(),
                    _ => break,
                },
                _ => break,
            }
        }
    }

    fn eat_ident(&mut self) -> Symbol {
        let start = self.pos;
        self.skip_id_continue();
        Symbol::intern(&self.src[start..self.pos])
    }

    fn ident(&mut self) -> PResult<TokenKind> {
        let start = self.pos;
        let name = self.eat_ident();
        if matches!(self.byte(0), b'#' | b'"' | b'\'') && self.edition >= Edition::Edition2021 {
            return self.error("unknown prefix", start);
        }
        Ok(TokenKind::Ident(name, false))
    }

    fn suffix(&mut self) -> Option<Symbol> {
        self.starts_ident(self.pos).then(|| self.eat_ident())
    }

    fn literal(&mut self, kind: LitKind) -> TokenKind {
        TokenKind::Literal(Lit {
            kind,
            symbol: super::symbol::kw::Empty,
            suffix: self.suffix(),
        })
    }

    /// After the opening quote.
    fn string(&mut self, kind: LitKind, start: usize) -> PResult<TokenKind> {
        loop {
            let rest = self.bytes.get(self.pos..).unwrap_or_default();
            let Some(found) = memchr2(b'"', b'\\', rest) else {
                self.pos += rest.len();
                return self.error("unterminated double quote string", start);
            };
            self.pos += found + 1;
            if rest[found] == b'"' {
                break;
            }
            self.pos += 1;
        }
        Ok(self.literal(kind))
    }

    /// After the `r`.
    fn raw_string(&mut self, kind: fn(u8) -> LitKind, start: usize) -> PResult<TokenKind> {
        let hashes = self.bytes[self.pos..]
            .iter()
            .take_while(|b| **b == b'#')
            .count();
        self.pos += hashes;
        if self.byte(0) != b'"' {
            return self.error("found invalid character in raw string", start);
        }
        let Ok(count) = u8::try_from(hashes) else {
            return self.error("too many `#` symbols", start);
        };
        self.pos += 1;
        loop {
            let Some(quote) = memchr(b'"', &self.bytes[self.pos..]) else {
                return self.error("unterminated raw string", start);
            };
            self.pos += quote + 1;
            let rest = &self.bytes[self.pos..];
            if rest.len() >= hashes && rest[..hashes].iter().all(|b| *b == b'#') {
                self.pos += hashes;
                return Ok(self.literal(kind(count)));
            }
        }
    }

    /// After the opening quote.
    fn char_literal(&mut self, kind: LitKind, start: usize) -> PResult<TokenKind> {
        match self.char_at(self.pos) {
            Some('\\') if self.bytes[self.pos + 1..].starts_with(b"u{") => {
                while !matches!(self.byte(0), b'}' | b'\'' | b'\n' | 0) {
                    self.pos += 1;
                }
                self.pos += 1;
            }
            Some('\\') if self.byte(1) == b'x' => self.pos += 4,
            Some('\\') => self.pos += 2,
            Some('\'' | '\n' | '\r' | '\t') | None => {
                return self.error("invalid character literal", start);
            }
            Some(c) => self.pos += c.len_utf8(),
        }
        if self.byte(0) != b'\'' {
            self.pos = self.pos.min(self.bytes.len());
            return self.error("unterminated character literal", start);
        }
        self.pos += 1;
        Ok(self.literal(kind))
    }

    fn lifetime_or_char(&mut self) -> PResult<TokenKind> {
        let start = self.pos;
        self.pos += 1;
        let first = self.char_at(self.pos);
        let quoted = first.is_some_and(|c| {
            self.bytes.get(self.pos + c.len_utf8()) == Some(&b'\'') || !is_id_start(c)
        });
        if quoted || first.is_none() {
            return self.char_literal(LitKind::Char, start);
        }
        if self.byte(0) == b'r'
            && self.byte(1) == b'#'
            && self.edition >= Edition::Edition2021
            && self.starts_ident(self.pos + 2)
        {
            self.pos += 2;
            let name = self.pos;
            self.skip_id_continue();
            let name = Symbol::intern(&format!("'{}", &self.src[name..self.pos]));
            return Ok(TokenKind::Lifetime(name, true));
        }
        self.skip_id_continue();
        match self.byte(0) {
            b'\'' => return self.error("character literal may only contain one codepoint", start),
            b'#' if self.edition >= Edition::Edition2021 => {
                return self.error("unknown prefix", start);
            }
            _ => {}
        }
        Ok(TokenKind::Lifetime(
            Symbol::intern(&self.src[start..self.pos]),
            false,
        ))
    }

    fn eat_digits(&mut self, digit: fn(&u8) -> bool) -> bool {
        let start = self.pos;
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|b| *b == b'_' || digit(b))
        {
            self.pos += 1;
        }
        self.bytes[start..self.pos].iter().any(digit)
    }

    fn exponent(&mut self) -> bool {
        self.pos += 1;
        if matches!(self.byte(0), b'+' | b'-') {
            self.pos += 1;
        }
        self.eat_digits(u8::is_ascii_digit)
    }

    fn number(&mut self) -> PResult<TokenKind> {
        let start = self.pos;
        let mut kind = LitKind::Integer;
        let mut valid = true;
        match (self.byte(0), self.byte(1)) {
            (b'0', b'x') => {
                self.pos += 2;
                valid = self.eat_digits(u8::is_ascii_hexdigit);
            }
            (b'0', b'b' | b'o') => {
                self.pos += 2;
                valid = self.eat_digits(u8::is_ascii_digit);
            }
            _ => {
                self.eat_digits(u8::is_ascii_digit);
            }
        }
        if self.byte(0) == b'.' && self.byte(1) != b'.' && !self.starts_ident(self.pos + 1) {
            kind = LitKind::Float;
            self.pos += 1;
            if self.byte(0).is_ascii_digit() {
                self.eat_digits(u8::is_ascii_digit);
                if matches!(self.byte(0), b'e' | b'E') {
                    valid &= self.exponent();
                }
            }
        } else if matches!(self.byte(0), b'e' | b'E') {
            kind = LitKind::Float;
            valid &= self.exponent();
        }
        if !valid {
            return self.error("no valid digits found for number", start);
        }
        let symbol = Symbol::intern(&self.src[start..self.pos]);
        let suffix = self.suffix();
        Ok(TokenKind::Literal(Lit {
            kind,
            symbol,
            suffix,
        }))
    }
}
