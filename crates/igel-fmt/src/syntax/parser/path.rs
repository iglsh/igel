use super::super::ast::*;
use super::super::token::{Token, TokenKind};
use super::{PResult, Parser};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PathStyle {
    /// Generic arguments need `::`, since `<` compares.
    Expr,
    Pat,
    /// Generic arguments, with `::` or without.
    Type,
    /// No generic arguments: visibilities, imports, attributes.
    Mod,
}

impl Parser {
    pub(super) fn eat_path_sep(&mut self) -> bool {
        self.eat(TokenKind::PathSep)
    }

    /// `::{` or `::*`
    pub(super) fn is_import_coupler(&self) -> bool {
        self.check(TokenKind::PathSep)
            && self.look_ahead(1, |t| {
                matches!(t.kind, TokenKind::Star | TokenKind::OpenBrace)
            })
    }

    /// After the `<`.
    pub(super) fn parse_qpath(&mut self, style: PathStyle) -> PResult<(Box<QSelf>, Path)> {
        let lo = self.prev_token.span;
        let ty = self.parse_ty()?;
        let mut segments = Vec::new();
        let path_span = if self.eat_keyword(kw::As) {
            let path = self.parse_path(PathStyle::Type)?;
            segments = path.segments;
            path.span
        } else {
            self.token.span
        };
        self.expect_gt()?;
        let position = segments.len();
        if !self.is_import_coupler() {
            self.expect(TokenKind::PathSep)?;
            self.parse_path_segments(&mut segments, style)?;
        }
        let qself = QSelf {
            ty,
            path_span,
            position,
        };
        let span = lo.to(self.prev_token.span);
        Ok((Box::new(qself), Path { segments, span }))
    }

    pub fn parse_path(&mut self, style: PathStyle) -> PResult<Path> {
        let lo = self.token.span;
        let mut segments = Vec::with_capacity(1);
        if self.eat_path_sep() {
            segments.push(PathSegment::path_root(lo.shrink_to_lo()));
        }
        self.parse_path_segments(&mut segments, style)?;
        let span = lo.to(self.prev_token.span);
        Ok(Path { segments, span })
    }

    fn parse_path_segments(
        &mut self,
        segments: &mut Vec<PathSegment>,
        style: PathStyle,
    ) -> PResult<()> {
        loop {
            segments.push(self.parse_path_segment(style)?);
            if self.is_import_coupler() || !self.eat_path_sep() {
                return Ok(());
            }
        }
    }

    pub(super) fn parse_path_segment_ident(&mut self) -> PResult<Ident> {
        match self.token.ident() {
            Some(ident) if self.token.is_path_segment_keyword() => {
                self.bump();
                Ok(ident)
            }
            _ => self.parse_ident(),
        }
    }

    pub(super) fn parse_path_segment(&mut self, style: PathStyle) -> PResult<PathSegment> {
        let ident = self.parse_path_segment_ident()?;
        let is_args_start = |t: &Token| {
            matches!(
                t.kind,
                TokenKind::Lt | TokenKind::Shl | TokenKind::OpenParen | TokenKind::LArrow
            )
        };
        let has_args = style == PathStyle::Type && is_args_start(&self.token)
            || style != PathStyle::Mod
                && self.check(TokenKind::PathSep)
                && self.look_ahead(1, is_args_start);
        if !has_args {
            return Ok(PathSegment::from_ident(ident));
        }
        self.eat_path_sep();
        let lo = self.token.span;
        let args = if self.eat_lt() {
            let args = self.parse_angle_args()?;
            self.expect_gt()?;
            let span = lo.to(self.prev_token.span);
            AngleBracketed(AngleBracketedArgs { args, span })
        } else if self.look_ahead(1, |t| *t == TokenKind::DotDot) {
            self.bump();
            self.bump();
            self.expect(TokenKind::CloseParen)?;
            ParenthesizedElided(lo.to(self.prev_token.span))
        } else {
            let (inputs, _) = self.parse_paren_comma_seq(Self::parse_ty)?;
            let inputs_span = lo.to(self.prev_token.span);
            let output = self.parse_ret_ty(false)?;
            Parenthesized(ParenthesizedArgs {
                span: lo.to(self.prev_token.span),
                inputs,
                inputs_span,
                output,
            })
        };
        Ok(PathSegment {
            ident,
            args: Some(Box::new(args)),
        })
    }

    /// Up to the `>`.
    fn parse_angle_args(&mut self) -> PResult<Vec<AngleBracketedArg>> {
        let mut args = Vec::new();
        while let Some(arg) = self.parse_angle_arg()? {
            args.push(arg);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        Ok(args)
    }

    fn parse_angle_arg(&mut self) -> PResult<Option<AngleBracketedArg>> {
        let lo = self.token.span;
        let Some(arg) = self.parse_generic_arg()? else {
            return Ok(None);
        };
        if !matches!(self.token.kind, TokenKind::Colon | TokenKind::Eq) {
            return Ok(Some(AngleBracketedArg::Arg(arg)));
        }
        let GenericArg::Type(ty) = arg else {
            return self.unexpected("`,` or `>`");
        };
        let TyKind::Path(None, mut path) = ty.kind else {
            return self.unexpected("`,` or `>`");
        };
        if path.segments.len() != 1 {
            return self.unexpected("`,` or `>`");
        }
        let PathSegment { ident, args } = path.segments.remove(0);
        let kind = if self.eat(TokenKind::Colon) {
            AssocItemConstraintKind::Bound {
                bounds: self.parse_generic_bounds()?,
            }
        } else {
            self.bump();
            let term = match self.parse_generic_arg()? {
                Some(GenericArg::Type(ty)) => Term::Ty(ty),
                Some(GenericArg::Const(value)) => Term::Const(value),
                Some(GenericArg::Lifetime(_)) | None => {
                    return self.error("expected type or constant after `=`");
                }
            };
            AssocItemConstraintKind::Equality { term }
        };
        Ok(Some(AngleBracketedArg::Constraint(AssocItemConstraint {
            ident,
            gen_args: args.map(|a| *a),
            kind,
            span: lo.to(self.prev_token.span),
        })))
    }

    fn parse_generic_arg(&mut self) -> PResult<Option<GenericArg>> {
        Ok(Some(
            if self.token.is_lifetime() && self.look_ahead(1, |t| !t.is_like_plus()) {
                match self.eat_lifetime() {
                    Some(lifetime) => GenericArg::Lifetime(lifetime),
                    None => return Ok(None),
                }
            } else if self.token.can_begin_const_arg() {
                GenericArg::Const(self.parse_const_arg()?)
            } else if self.check_keyword(kw::Const)
                && self.look_ahead(1, |t| *t == TokenKind::OpenBrace)
            {
                let value = self.parse_const_block()?;
                GenericArg::Const(AnonConst { value })
            } else if self.check_type() {
                GenericArg::Type(self.parse_ty()?)
            } else {
                return Ok(None);
            },
        ))
    }

    /// A block or a literal: anything longer needs braces.
    pub(super) fn parse_const_arg(&mut self) -> PResult<AnonConst> {
        let value = if self.check(TokenKind::OpenBrace) {
            self.parse_expr_block(None, self.token.span, BlockCheckMode::Default)?
        } else {
            self.parse_literal_maybe_minus()?
        };
        Ok(AnonConst { value })
    }
}
