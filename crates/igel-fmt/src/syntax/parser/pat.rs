use super::super::ast::*;
use super::super::span::respan;
use super::super::token::{Token, TokenKind};
use super::{PResult, Parser, PathStyle};

impl Parser {
    fn mk_pat(&self, span: Span, kind: PatKind) -> Pat {
        Pat { kind, span }
    }

    pub fn parse_pat_no_top_alt(&mut self) -> PResult<Pat> {
        self.parse_pat_with_range(true)
    }

    /// `A | B`, with or without a `|` at the start.
    pub(super) fn parse_pat_no_top_guard(&mut self) -> PResult<Pat> {
        let lo = self.token.span;
        let leading_vert = self.eat(TokenKind::Or);
        let first = self.parse_pat_no_top_alt()?;
        if !self.check(TokenKind::Or) && !leading_vert {
            return Ok(first);
        }
        let mut pats = vec![first];
        while self.eat(TokenKind::Or) {
            pats.push(self.parse_pat_no_top_alt()?);
        }
        Ok(self.mk_pat(lo.to(self.prev_token.span), PatKind::Or(pats)))
    }

    /// `A | B if condition`
    pub fn parse_pat_allow_top_guard(&mut self) -> PResult<Pat> {
        let pat = self.parse_pat_no_top_guard()?;
        if !self.eat_keyword(kw::If) {
            return Ok(pat);
        }
        let if_span = self.prev_token.span;
        let cond = *self.parse_expr()?;
        let span = pat.span.to(cond.span);
        let guard = Guard {
            span_with_leading_if: if_span.to(cond.span),
            cond,
        };
        Ok(self.mk_pat(span, PatKind::Guard(Box::new(pat), Box::new(guard))))
    }

    /// The pattern of a `let` or of a parameter, where alternatives need parentheses.
    pub(super) fn parse_pat_before_ty(&mut self) -> PResult<Box<Pat>> {
        let pat = self.parse_pat_no_top_guard()?;
        if let PatKind::Or(_) = pat.kind {
            return self.error_at("`|` is not allowed here without parentheses", pat.span);
        }
        Ok(Box::new(pat))
    }

    fn parse_pats_to(&mut self, close: TokenKind) -> PResult<(Vec<Pat>, bool)> {
        self.bump();
        self.parse_comma_seq_to_end(close, Self::parse_pat_allow_top_guard)
    }

    fn parse_pat_with_range(&mut self, allow_range: bool) -> PResult<Pat> {
        let lo = self.token.span;
        let kind = match self.token.kind {
            TokenKind::And | TokenKind::AndAnd => {
                self.break_and_eat(TokenKind::And);
                if self.token.is_lifetime() {
                    return self.unexpected("pattern");
                }
                let (pinned, mutbl) = self.parse_pin_and_mut();
                let pat = self.parse_pat_with_range(false)?;
                PatKind::Ref(Box::new(pat), pinned, mutbl)
            }
            TokenKind::OpenParen => {
                let (mut pats, trailing) = self.parse_pats_to(TokenKind::CloseParen)?;
                if pats.len() == 1 && !trailing && !matches!(pats[0].kind, PatKind::Rest) {
                    PatKind::Paren(Box::new(pats.remove(0)))
                } else {
                    PatKind::Tuple(pats)
                }
            }
            TokenKind::OpenBracket => {
                PatKind::Slice(self.parse_pats_to(TokenKind::CloseBracket)?.0)
            }
            TokenKind::DotDot if !self.is_pat_range_end_start(1) => {
                self.bump();
                PatKind::Rest
            }
            TokenKind::DotDot | TokenKind::DotDotEq => match self.parse_range_end() {
                Some(form) => PatKind::Range(None, Some(self.parse_pat_range_end()?), form),
                None => return self.unexpected("pattern"),
            },
            TokenKind::Bang => {
                self.bump();
                PatKind::Never
            }
            _ => self.parse_pat_word_or_literal(lo)?,
        };
        let pat = self.mk_pat(lo.to(self.prev_token.span), kind);
        if !allow_range
            && let PatKind::Range(.., form) = &pat.kind
            && form.node != RangeEnd::Included(RangeSyntax::DotDotDot)
        {
            return self.error_at(
                "the range pattern here has ambiguous interpretation",
                pat.span,
            );
        }
        Ok(pat)
    }

    fn parse_pat_word_or_literal(&mut self, lo: Span) -> PResult<PatKind> {
        if self.eat_keyword(kw::Underscore) {
            return Ok(PatKind::Wild);
        }
        if self.eat_keyword(kw::Mut) {
            let by_ref = self.parse_byref();
            return self.parse_pat_ident(BindingMode(by_ref, Mutability::Mut));
        }
        if self.check_keyword(kw::Ref) {
            let by_ref = self.parse_byref();
            return self.parse_pat_ident(BindingMode(by_ref, Mutability::Not));
        }
        if self.eat_keyword(kw::Box) {
            return Ok(PatKind::Box(Box::new(self.parse_pat_with_range(false)?)));
        }
        if self.check_inline_const(0) {
            let begin = self.parse_const_block()?;
            return self.finish_pat_expr(begin);
        }
        if self.can_be_ident_pat() {
            return self.parse_pat_ident(BindingMode::NONE);
        }
        if self.check_path() {
            let (qself, path) = self.parse_maybe_qpath(PathStyle::Pat)?;
            return match self.token.kind {
                TokenKind::Bang if qself.is_none() => {
                    self.bump();
                    let args = self.parse_delim_args()?;
                    Ok(PatKind::MacCall(Box::new(MacCall { path, args })))
                }
                TokenKind::OpenBrace => {
                    self.bump();
                    let (fields, rest) = self.parse_pat_fields()?;
                    Ok(PatKind::Struct(qself, path, fields, rest))
                }
                TokenKind::OpenParen => {
                    let (pats, _) = self.parse_pats_to(TokenKind::CloseParen)?;
                    Ok(PatKind::TupleStruct(qself, path, pats))
                }
                _ if self.token.is_range_separator() => {
                    let span = lo.to(self.prev_token.span);
                    let begin = self.mk_expr(span, ExprKind::Path(qself, path));
                    self.finish_pat_expr(begin)
                }
                _ => Ok(PatKind::Path(qself, path)),
            };
        }
        if self.token.is_literal() || self.token.is_bool_lit() || self.check(TokenKind::Minus) {
            let begin = self.parse_literal_maybe_minus()?;
            return self.finish_pat_expr(begin);
        }
        self.unexpected("pattern")
    }

    pub(super) fn parse_maybe_qpath(
        &mut self,
        style: PathStyle,
    ) -> PResult<(Option<Box<QSelf>>, Path)> {
        if self.eat_lt() {
            let (qself, path) = self.parse_qpath(style)?;
            Ok((Some(qself), path))
        } else {
            Ok((None, self.parse_path(style)?))
        }
    }

    /// `ref`, `ref mut`, `ref pin mut`, `ref pin const` or nothing.
    fn parse_byref(&mut self) -> ByRef {
        if self.eat_keyword(kw::Ref) {
            let (pinned, mutbl) = self.parse_pin_and_mut();
            ByRef::Yes(pinned, mutbl)
        } else {
            ByRef::No
        }
    }

    /// A value that is the whole pattern or the start of a range.
    fn finish_pat_expr(&mut self, begin: Box<Expr>) -> PResult<PatKind> {
        let Some(form) = self.parse_range_end() else {
            return Ok(PatKind::Expr(begin));
        };
        let end = if self.is_pat_range_end_start(0) {
            Some(self.parse_pat_range_end()?)
        } else if form.node == RangeEnd::Excluded {
            None
        } else {
            return self.error_at("inclusive range with no end", form.span);
        };
        Ok(PatKind::Range(Some(begin), end, form))
    }

    fn parse_range_end(&mut self) -> Option<Spanned<RangeEnd>> {
        let node = match self.token.kind {
            TokenKind::DotDotDot => RangeEnd::Included(RangeSyntax::DotDotDot),
            TokenKind::DotDotEq => RangeEnd::Included(RangeSyntax::DotDotEq),
            TokenKind::DotDot => RangeEnd::Excluded,
            _ => return None,
        };
        self.bump();
        Some(respan(self.prev_token.span, node))
    }

    fn is_pat_range_end_start(&self, n: usize) -> bool {
        self.check_inline_const(n)
            || self.look_ahead(n, |t: &Token| {
                t.is_path_start(self.edition())
                    || matches!(t.kind, TokenKind::Literal(..) | TokenKind::Minus)
                    || t.is_bool_lit()
            })
    }

    fn parse_pat_range_end(&mut self) -> PResult<Box<Expr>> {
        if self.check_inline_const(0) {
            return self.parse_const_block();
        }
        if self.check_path() {
            let lo = self.token.span;
            let (qself, path) = self.parse_maybe_qpath(PathStyle::Pat)?;
            let span = lo.to(self.prev_token.span);
            return Ok(self.mk_expr(span, ExprKind::Path(qself, path)));
        }
        self.parse_literal_maybe_minus()
    }

    fn can_be_ident_pat(&self) -> bool {
        self.token.is_non_reserved_ident(self.edition())
            && self.look_ahead(1, |t| {
                !matches!(
                    t.kind,
                    TokenKind::OpenParen
                        | TokenKind::OpenBrace
                        | TokenKind::DotDotDot
                        | TokenKind::DotDotEq
                        | TokenKind::DotDot
                        | TokenKind::PathSep
                        | TokenKind::Bang
                )
            })
    }

    fn parse_pat_ident(&mut self, mode: BindingMode) -> PResult<PatKind> {
        let ident = if self.check_keyword(kw::SelfLower) {
            self.parse_path_segment_ident()?
        } else {
            self.parse_ident()?
        };
        let sub = if self.eat(TokenKind::At) {
            Some(Box::new(self.parse_pat_no_top_alt()?))
        } else {
            None
        };
        Ok(PatKind::Ident(mode, ident, sub))
    }

    /// Up to and with the `}`.
    fn parse_pat_fields(&mut self) -> PResult<(Vec<PatField>, PatFieldsRest)> {
        let mut fields = Vec::new();
        loop {
            if self.eat(TokenKind::CloseBrace) {
                return Ok((fields, PatFieldsRest::None));
            }
            let attrs = self.parse_outer_attributes()?;
            if attrs.is_empty() && self.eat(TokenKind::DotDot) {
                let span = self.prev_token.span;
                self.expect(TokenKind::CloseBrace)?;
                return Ok((fields, PatFieldsRest::Rest(span)));
            }
            fields.push(self.parse_pat_field(attrs)?);
            if !self.eat(TokenKind::Comma) && !self.check(TokenKind::CloseBrace) {
                return self.unexpected("`,` or `}`");
            }
        }
    }

    fn parse_pat_field(&mut self, attrs: AttrVec) -> PResult<PatField> {
        let lo = self.token.span;
        if self.look_ahead(1, |t| *t == TokenKind::Colon) {
            let ident = self.parse_field_name()?;
            self.bump();
            let pat = self.parse_pat_allow_top_guard()?;
            return Ok(PatField {
                ident,
                span: lo.to(pat.span),
                pat: Box::new(pat),
                is_shorthand: false,
                attrs,
            });
        }
        let is_box = self.eat_keyword(kw::Box);
        let binding_lo = self.token.span;
        let mutbl = self.parse_mutability();
        let by_ref = self.parse_byref();
        let ident = self.parse_ident()?;
        let kind = PatKind::Ident(BindingMode(by_ref, mutbl), ident, None);
        let mut pat = self.mk_pat(binding_lo.to(ident.span), kind);
        let span = lo.to(ident.span);
        if is_box {
            pat = self.mk_pat(span, PatKind::Box(Box::new(pat)));
        }
        Ok(PatField {
            ident,
            pat: Box::new(pat),
            is_shorthand: true,
            attrs,
            span,
        })
    }
}
