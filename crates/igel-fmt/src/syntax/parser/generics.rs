use super::super::ast::*;
use super::super::token::{Token, TokenKind};
use super::{PResult, Parser};

impl Parser {
    /// Whether the `<` at `n` begins generics and not a qualified path.
    pub(super) fn choose_generics_over_qpath(&self, n: usize) -> bool {
        self.look_ahead(n, |t| *t == TokenKind::Lt)
            && (self.look_ahead(n + 1, |t| {
                matches!(t.kind, TokenKind::Pound | TokenKind::Gt)
            }) || self.look_ahead(n + 1, |t| t.is_lifetime() || t.is_ident())
                && self.look_ahead(n + 2, |t| {
                    matches!(
                        t.kind,
                        TokenKind::Gt | TokenKind::Comma | TokenKind::Colon | TokenKind::Eq
                    )
                })
                || self.is_keyword_ahead(n + 1, &[kw::Const]))
    }

    pub(super) fn empty_generics(&self) -> Generics {
        Generics {
            params: Vec::new(),
            where_clause: self.empty_where_clause(),
            span: self.prev_token.span.shrink_to_hi(),
        }
    }

    pub(super) fn parse_generics(&mut self) -> PResult<Generics> {
        if !self.eat_lt() {
            return Ok(self.empty_generics());
        }
        let lo = self.prev_token.span;
        let params = self.parse_generic_params()?;
        self.expect_gt()?;
        let span = lo.to(self.prev_token.span);
        Ok(Generics {
            params,
            where_clause: self.empty_where_clause(),
            span,
        })
    }

    /// `for<'a>`
    pub(super) fn parse_higher_ranked_binder(&mut self) -> PResult<(Vec<GenericParam>, bool)> {
        if !self.eat_keyword(kw::For) {
            return Ok((Vec::new(), false));
        }
        self.expect_lt()?;
        let params = self.parse_generic_params()?;
        self.expect_gt()?;
        Ok((params, true))
    }

    /// Up to the `>`.
    pub(super) fn parse_generic_params(&mut self) -> PResult<Vec<GenericParam>> {
        let mut params = Vec::new();
        loop {
            let attrs = self.parse_outer_attributes()?;
            let param = if let Some(lifetime) = self.eat_lifetime() {
                let mut colon_span = None;
                let mut bounds = Vec::new();
                if self.eat(TokenKind::Colon) {
                    colon_span = Some(self.prev_token.span);
                    bounds = self.parse_lt_param_bounds()?;
                }
                GenericParam {
                    ident: lifetime.ident,
                    attrs,
                    bounds,
                    kind: GenericParamKind::Lifetime,
                    colon_span,
                }
            } else if self.check_keyword(kw::Const) {
                self.parse_const_param(attrs)?
            } else if self.token.is_ident() {
                self.parse_ty_param(attrs)?
            } else if attrs.is_empty() {
                break;
            } else {
                return self.error("trailing attribute after generic parameter");
            };
            params.push(param);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        Ok(params)
    }

    fn parse_lt_param_bounds(&mut self) -> PResult<GenericBounds> {
        let mut bounds = Vec::new();
        while let Some(lifetime) = self.eat_lifetime() {
            bounds.push(GenericBound::Outlives(lifetime));
            if !self.eat_plus() {
                break;
            }
        }
        Ok(bounds)
    }

    fn parse_ty_param(&mut self, attrs: AttrVec) -> PResult<GenericParam> {
        let ident = self.parse_ident()?;
        let mut colon_span = None;
        let mut bounds = Vec::new();
        if self.eat(TokenKind::Colon) {
            colon_span = Some(self.prev_token.span);
            bounds = self.parse_generic_bounds()?;
        }
        let default = if self.eat(TokenKind::Eq) {
            Some(self.parse_ty()?)
        } else {
            None
        };
        Ok(GenericParam {
            ident,
            attrs,
            bounds,
            kind: GenericParamKind::Type { default },
            colon_span,
        })
    }

    fn parse_const_param(&mut self, attrs: AttrVec) -> PResult<GenericParam> {
        let const_span = self.token.span;
        self.expect_keyword(kw::Const)?;
        let ident = self.parse_ident()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_ty()?;
        let default = if self.eat(TokenKind::Eq) {
            let default = if self.check_inline_const(0) {
                AnonConst {
                    value: self.parse_const_block()?,
                }
            } else if self.token.can_begin_const_arg() {
                self.parse_const_arg()?
            } else {
                let span = self.token.span;
                let path = Path::from_ident(self.parse_ident()?);
                AnonConst {
                    value: self.mk_expr(span, ExprKind::Path(None, path)),
                }
            };
            Some(default)
        } else {
            None
        };
        Ok(GenericParam {
            ident,
            attrs,
            bounds: Vec::new(),
            kind: GenericParamKind::Const {
                ty,
                span: const_span.to(self.prev_token.span),
                default,
            },
            colon_span: None,
        })
    }

    pub(super) fn empty_where_clause(&self) -> WhereClause {
        WhereClause {
            has_where_token: false,
            predicates: Vec::new(),
            span: self.prev_token.span.shrink_to_hi(),
        }
    }

    pub(super) fn parse_where_clause(&mut self) -> PResult<WhereClause> {
        if !self.eat_keyword(kw::Where) {
            return Ok(self.empty_where_clause());
        }
        let where_lo = self.prev_token.span;
        let mut predicates = Vec::new();
        loop {
            let attrs = self.parse_outer_attributes()?;
            let lo = self.token.span;
            let kind =
                if self.token.is_lifetime() && self.look_ahead(1, |t: &Token| !t.is_like_plus()) {
                    let Some(lifetime) = self.eat_lifetime() else {
                        break;
                    };
                    self.expect(TokenKind::Colon)?;
                    WherePredicateKind::RegionPredicate(WhereRegionPredicate {
                        lifetime,
                        bounds: self.parse_lt_param_bounds()?,
                    })
                } else if self.check_type() {
                    let (bound_generic_params, _) = self.parse_higher_ranked_binder()?;
                    let bounded_ty = self.parse_ty()?;
                    self.expect(TokenKind::Colon)?;
                    WherePredicateKind::BoundPredicate(WhereBoundPredicate {
                        bound_generic_params,
                        bounded_ty,
                        bounds: self.parse_generic_bounds()?,
                    })
                } else if attrs.is_empty() {
                    break;
                } else {
                    return self.error("expected a where predicate after the attribute");
                };
            predicates.push(WherePredicate {
                attrs,
                kind,
                span: lo.to(self.prev_token.span),
            });
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        Ok(WhereClause {
            has_where_token: true,
            predicates,
            span: where_lo.to(self.prev_token.span),
        })
    }
}
