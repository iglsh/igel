use super::super::ast::*;
use super::super::token::{Token, TokenKind};
use super::{PResult, Parser, PathStyle};

/// Where a type is, as far as that decides what it may be.
#[derive(Clone, Copy)]
struct TyContext {
    /// `A + B` is one type.
    allow_plus: bool,
    allow_c_variadic: bool,
}

impl Parser {
    pub fn parse_ty(&mut self) -> PResult<Box<Ty>> {
        self.parse_ty_common(TyContext {
            allow_plus: true,
            allow_c_variadic: false,
        })
    }

    pub(super) fn parse_ty_no_plus(&mut self) -> PResult<Box<Ty>> {
        self.parse_ty_common(TyContext {
            allow_plus: false,
            allow_c_variadic: false,
        })
    }

    pub(super) fn parse_ty_for_param(&mut self) -> PResult<Box<Ty>> {
        self.parse_ty_common(TyContext {
            allow_plus: true,
            allow_c_variadic: true,
        })
    }

    pub(super) fn parse_ret_ty(&mut self, allow_plus: bool) -> PResult<FnRetTy> {
        let lo = self.prev_token.span.shrink_to_hi();
        Ok(if self.eat(TokenKind::RArrow) {
            FnRetTy::Ty(self.parse_ty_common(TyContext {
                allow_plus,
                allow_c_variadic: false,
            })?)
        } else {
            FnRetTy::Default(lo)
        })
    }

    pub(super) fn mk_ty(&self, span: Span, kind: TyKind) -> Box<Ty> {
        Box::new(Ty { kind, span })
    }

    fn parse_ty_common(&mut self, context: TyContext) -> PResult<Box<Ty>> {
        let lo = self.token.span;
        let mut has_many_bounds = false;
        let kind = match self.token.kind {
            TokenKind::OpenParen => self.parse_paren_start_ty(lo, context.allow_plus)?,
            TokenKind::Bang => {
                self.bump();
                TyKind::Never
            }
            TokenKind::Star => {
                self.bump();
                let mutbl = if self.eat_keyword(kw::Mut) {
                    Mutability::Mut
                } else {
                    self.expect_keyword(kw::Const)?;
                    Mutability::Not
                };
                TyKind::Ptr(self.parse_ty_no_plus()?, mutbl)
            }
            TokenKind::OpenBracket => {
                self.bump();
                let ty = self.parse_ty()?;
                let kind = if self.eat(TokenKind::Semi) {
                    TyKind::Array(ty, self.parse_expr_anon_const()?)
                } else {
                    TyKind::Slice(ty)
                };
                self.expect(TokenKind::CloseBracket)?;
                kind
            }
            TokenKind::And | TokenKind::AndAnd => {
                self.break_and_eat(TokenKind::And);
                let lifetime = self.eat_lifetime();
                let (pinned, mutbl) = self.parse_pin_and_mut();
                let ty = self.parse_ty_no_plus()?;
                match pinned {
                    Pinnedness::Not => TyKind::Ref(lifetime, ty, mutbl),
                    Pinnedness::Pinned => TyKind::PinnedRef(lifetime, ty, mutbl),
                }
            }
            TokenKind::DotDotDot if context.allow_c_variadic => {
                self.bump();
                TyKind::CVarArgs
            }
            _ => self.parse_named_ty(lo, context, &mut has_many_bounds)?,
        };
        if has_many_bounds && !context.allow_plus {
            return self.error_at("ambiguous `+` in a type", lo.to(self.prev_token.span));
        }
        Ok(self.mk_ty(lo.to(self.prev_token.span), kind))
    }

    /// Types that begin with a word, and trait objects without `dyn`.
    fn parse_named_ty(
        &mut self,
        lo: Span,
        context: TyContext,
        has_many_bounds: &mut bool,
    ) -> PResult<TyKind> {
        if self.eat_keyword(kw::Underscore) {
            return Ok(TyKind::Infer);
        }
        if self.check_keyword(kw::Typeof) {
            self.bump();
            self.parse_delim_args()?;
            return Ok(TyKind::Builtin);
        }
        if self.check_fn_front_matter(false) {
            return self.parse_ty_fn_ptr(Vec::new());
        }
        if self.check_keyword(kw::For) {
            let (generic_params, _) = self.parse_higher_ranked_binder()?;
            if self.check_fn_front_matter(false) {
                return self.parse_ty_fn_ptr(generic_params);
            }
            let path = self.parse_path(PathStyle::Type)?;
            let more = context.allow_plus && self.token.is_like_plus();
            return self.finish_bare_trait_object(generic_params, path, lo, more, Parens::No);
        }
        if self.check_keyword(kw::Impl) || self.can_begin_dyn_ty() {
            let is_impl = self.check_keyword(kw::Impl);
            self.bump();
            let bounds = self.parse_generic_bounds()?;
            *has_many_bounds = bounds.len() > 1 || self.prev_token == TokenKind::Plus;
            return Ok(if is_impl {
                TyKind::ImplTrait(bounds)
            } else {
                TyKind::TraitObject(bounds, TraitObjectSyntax::Dyn)
            });
        }
        if self.eat_lt() {
            let (qself, path) = self.parse_qpath(PathStyle::Type)?;
            return Ok(TyKind::Path(Some(qself), path));
        }
        if self.eat_builtin_syntax()?.is_some() {
            return Ok(TyKind::Builtin);
        }
        if self.check_path() {
            let path = self.parse_path(PathStyle::Type)?;
            if self.eat(TokenKind::Bang) {
                let args = self.parse_delim_args()?;
                return Ok(TyKind::MacCall(Box::new(MacCall { path, args })));
            }
            if context.allow_plus && self.token.is_like_plus() {
                return self.finish_bare_trait_object(Vec::new(), path, lo, true, Parens::No);
            }
            return Ok(TyKind::Path(None, path));
        }
        if self.can_begin_bound() {
            if self.token.is_lifetime() && !self.look_ahead(1, Token::is_like_plus) {
                return self.unexpected("type");
            }
            let bounds = self.parse_generic_bounds_common(context.allow_plus)?;
            return Ok(TyKind::TraitObject(bounds, TraitObjectSyntax::None));
        }
        if self.check_keyword(kw::Unsafe) && self.look_ahead(1, |t| *t == TokenKind::Lt) {
            self.bump();
            self.expect_lt()?;
            let generic_params = self.parse_generic_params()?;
            self.expect_gt()?;
            let inner_ty = self.parse_ty()?;
            return Ok(TyKind::UnsafeBinder(Box::new(UnsafeBinderTy {
                generic_params,
                inner_ty,
            })));
        }
        self.unexpected("type")
    }

    fn parse_paren_start_ty(&mut self, lo: Span, allow_plus: bool) -> PResult<TyKind> {
        let mut inside_has_trailing_plus = false;
        let (mut tys, trailing) = self.parse_paren_comma_seq(|p| {
            let ty = p.parse_ty()?;
            inside_has_trailing_plus = p.prev_token == TokenKind::Plus;
            Ok(ty)
        })?;
        if tys.len() != 1 || trailing {
            return Ok(TyKind::Tup(tys));
        }
        let ty = tys.remove(0);
        if !(allow_plus && self.token.is_like_plus()) {
            return Ok(TyKind::Paren(ty));
        }
        match ty.kind {
            TyKind::Path(None, path) => {
                self.finish_bare_trait_object(Vec::new(), path, lo, true, Parens::Yes)
            }
            TyKind::TraitObject(mut bounds, TraitObjectSyntax::None)
                if bounds.len() == 1 && !inside_has_trailing_plus =>
            {
                self.eat_plus();
                bounds.extend(self.parse_generic_bounds()?);
                Ok(TyKind::TraitObject(bounds, TraitObjectSyntax::None))
            }
            _ => Ok(TyKind::Paren(ty)),
        }
    }

    fn finish_bare_trait_object(
        &mut self,
        bound_generic_params: Vec<GenericParam>,
        path: Path,
        lo: Span,
        parse_plus: bool,
        parens: Parens,
    ) -> PResult<TyKind> {
        let mut bounds = vec![GenericBound::Trait(PolyTraitRef {
            bound_generic_params,
            modifiers: TraitBoundModifiers {
                constness: BoundConstness::Never,
                asyncness: BoundAsyncness::Normal,
                polarity: BoundPolarity::Positive,
            },
            trait_ref: TraitRef { path },
            span: lo.to(self.prev_token.span),
            parens,
        })];
        if parse_plus {
            self.eat_plus();
            bounds.extend(self.parse_generic_bounds()?);
        }
        Ok(TyKind::TraitObject(bounds, TraitObjectSyntax::None))
    }

    fn parse_ty_fn_ptr(&mut self, generic_params: Vec<GenericParam>) -> PResult<TyKind> {
        let lo = self.token.span;
        let header = self.parse_fn_front_matter()?;
        if header.constness != Const::No || header.coroutine_marker.is_some() {
            return self.error_at("an `fn` pointer type cannot be `const` or `async`", lo);
        }
        let decl = self.parse_fn_decl(|_| false, false)?;
        Ok(TyKind::FnPtr(Box::new(FnPtrTy {
            safety: header.safety,
            ext: header.ext,
            generic_params,
            decl,
            decl_span: lo.to(self.prev_token.span),
        })))
    }

    /// `dyn` is a name in the 2015 edition unless a bound follows.
    fn can_begin_dyn_ty(&self) -> bool {
        self.check_keyword(kw::Dyn)
            && (self.at_least_2018()
                || self.look_ahead(1, |t| {
                    (t.is_path_start(self.edition())
                        || t.is_lifetime()
                        || t.is_keyword(kw::For)
                        || matches!(t.kind, TokenKind::Question | TokenKind::OpenParen))
                        && !matches!(t.kind, TokenKind::Lt | TokenKind::Shl | TokenKind::PathSep)
                }))
    }

    pub(super) fn parse_generic_bounds(&mut self) -> PResult<GenericBounds> {
        self.parse_generic_bounds_common(true)
    }

    fn parse_generic_bounds_common(&mut self, allow_plus: bool) -> PResult<GenericBounds> {
        let mut bounds = Vec::new();
        while self.can_begin_bound() {
            bounds.push(self.parse_generic_bound()?);
            if !allow_plus || !self.eat_plus() {
                break;
            }
        }
        Ok(bounds)
    }

    /// `[const]`
    fn is_maybe_const(&self) -> bool {
        self.check(TokenKind::OpenBracket)
            && self.is_keyword_ahead(1, &[kw::Const])
            && self.look_ahead(2, |t| *t == TokenKind::CloseBracket)
    }

    fn can_begin_bound(&self) -> bool {
        self.check_path()
            || matches!(
                self.token.kind,
                TokenKind::Lifetime(..)
                    | TokenKind::Bang
                    | TokenKind::Question
                    | TokenKind::Tilde
                    | TokenKind::OpenParen
            )
            || self.is_keyword_ahead(0, &[kw::For, kw::Const, kw::Async, kw::Use])
            || self.is_maybe_const()
    }

    fn parse_generic_bound(&mut self) -> PResult<GenericBound> {
        let lo = self.token.span;
        if let Some(lifetime) = self.eat_lifetime() {
            return Ok(GenericBound::Outlives(lifetime));
        }
        if self.eat_keyword(kw::Use) {
            return self.parse_use_bound(lo);
        }
        let parens = if self.eat(TokenKind::OpenParen) {
            Parens::Yes
        } else {
            Parens::No
        };
        let (bound_generic_params, _) = self.parse_higher_ranked_binder()?;
        let modifiers = self.parse_trait_bound_modifiers()?;
        let path = self.parse_path(PathStyle::Type)?;
        if parens == Parens::Yes {
            self.expect(TokenKind::CloseParen)?;
        }
        Ok(GenericBound::Trait(PolyTraitRef {
            bound_generic_params,
            modifiers,
            trait_ref: TraitRef { path },
            span: lo.to(self.prev_token.span),
            parens,
        }))
    }

    /// After the `use`.
    fn parse_use_bound(&mut self, lo: Span) -> PResult<GenericBound> {
        self.expect_lt()?;
        let mut args = Vec::new();
        while !self.break_and_eat(TokenKind::Gt) {
            args.push(match self.eat_lifetime() {
                Some(lifetime) => PreciseCapturingArg::Lifetime(lifetime),
                None => {
                    PreciseCapturingArg::Arg(Path::from_ident(self.parse_path_segment_ident()?))
                }
            });
            if !self.eat(TokenKind::Comma) {
                self.expect_gt()?;
                break;
            }
        }
        Ok(GenericBound::Use(args, lo.to(self.prev_token.span)))
    }

    fn parse_trait_bound_modifiers(&mut self) -> PResult<TraitBoundModifiers> {
        let lo = self.token.span;
        let constness = if self.eat(TokenKind::Tilde) {
            self.expect_keyword(kw::Const)?;
            BoundConstness::Maybe(lo.to(self.prev_token.span))
        } else if self.is_maybe_const() {
            self.bump();
            self.bump();
            self.bump();
            BoundConstness::Maybe(lo.to(self.prev_token.span))
        } else if self.eat_keyword(kw::Const) {
            BoundConstness::Always(self.prev_token.span)
        } else {
            BoundConstness::Never
        };
        let asyncness = if self.at_least_2018() && self.eat_keyword(kw::Async) {
            BoundAsyncness::Async(self.prev_token.span)
        } else {
            BoundAsyncness::Normal
        };
        let polarity = if self.eat(TokenKind::Question) {
            BoundPolarity::Maybe(self.prev_token.span)
        } else if self.eat(TokenKind::Bang) {
            BoundPolarity::Negative(self.prev_token.span)
        } else {
            BoundPolarity::Positive
        };
        Ok(TraitBoundModifiers {
            constness,
            asyncness,
            polarity,
        })
    }
}
