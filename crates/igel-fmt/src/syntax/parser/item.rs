use super::super::ast::*;
use super::super::symbol::Edition;
use super::super::token::{Token, TokenKind};
use super::{PResult, Parser, PathStyle};

/// What the item is a part of.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum ItemContext {
    Module,
    Stmt,
    Trait,
    Impl,
    Foreign,
}

const TRAIT_PREFIXES: &[&[Symbol]] = &[
    &[kw::Trait],
    &[kw::Auto, kw::Trait],
    &[kw::Unsafe, kw::Trait],
    &[kw::Unsafe, kw::Auto, kw::Trait],
    &[kw::Const, kw::Trait],
    &[kw::Const, kw::Auto, kw::Trait],
    &[kw::Const, kw::Unsafe, kw::Trait],
    &[kw::Const, kw::Unsafe, kw::Auto, kw::Trait],
];

impl Parser {
    pub fn parse_crate(&mut self) -> PResult<Crate> {
        let (attrs, items, spans) = self.parse_mod(TokenKind::Eof)?;
        Ok(Crate {
            attrs,
            items,
            spans,
        })
    }

    /// Items up to `end`.
    fn parse_mod(&mut self, end: TokenKind) -> PResult<(AttrVec, Vec<Box<Item>>, ModSpans)> {
        let lo = self.token.span;
        let attrs = self.parse_inner_attributes()?;
        let mut items = Vec::new();
        while !self.check(end) {
            items.push(Box::new(self.parse_item_in(ItemContext::Module)?));
        }
        self.bump();
        let inner_span = lo.to(self.prev_token.span);
        Ok((attrs, items, ModSpans { inner_span }))
    }

    fn parse_item_in(&mut self, context: ItemContext) -> PResult<Item> {
        let attrs = self.parse_outer_attributes()?;
        match self.parse_item_common(attrs, context)? {
            Ok(item) => Ok(item),
            Err(_) => self.unexpected("item"),
        }
    }

    /// An item, as the arguments of a macro may be.
    pub fn parse_item(&mut self) -> PResult<Option<Item>> {
        let attrs = self.parse_outer_attributes()?;
        let has_attrs = !attrs.is_empty();
        match self.parse_item_common(attrs, ItemContext::Module)? {
            Ok(item) => Ok(Some(item)),
            Err(_) if has_attrs => self.unexpected("item after attributes"),
            Err(_) => Ok(None),
        }
    }

    /// Gives the attributes back if there is no item.
    pub(super) fn parse_item_common(
        &mut self,
        mut attrs: AttrVec,
        context: ItemContext,
    ) -> PResult<Result<Item, AttrVec>> {
        let lo = self.token.span;
        let vis = self.parse_visibility()?;
        let mut defaultness = self.parse_defaultness();
        let kind = self.parse_item_kind(&mut attrs, context, lo, &mut defaultness)?;
        match kind {
            Some(_) if defaultness != Defaultness::Implicit => {
                self.error_at("this item cannot be `default` or `final`", lo)
            }
            Some(kind) => Ok(Ok(Item {
                attrs,
                span: lo.to(self.prev_token.span),
                vis,
                kind,
            })),
            None if self.token.span != lo => self.unexpected("item"),
            None => Ok(Err(attrs)),
        }
    }

    fn parse_defaultness(&mut self) -> Defaultness {
        let is_default = self.check_keyword(kw::Default)
            && self.look_ahead(1, |t| t.non_raw_name().is_some_and(|n| n != kw::As));
        if is_default {
            self.bump();
            Defaultness::Default(self.prev_token.span)
        } else if self.eat_keyword(kw::Final) {
            Defaultness::Final(self.prev_token.span)
        } else {
            Defaultness::Implicit
        }
    }

    fn parse_item_kind(
        &mut self,
        attrs: &mut AttrVec,
        context: ItemContext,
        lo: Span,
        defaultness: &mut Defaultness,
    ) -> PResult<Option<ItemKind>> {
        let mut take_default = || std::mem::replace(defaultness, Defaultness::Implicit);
        let is_use = self.check_keyword(kw::Use)
            && self.look_ahead(1, |t| !matches!(t.kind, TokenKind::Or | TokenKind::OrOr));
        let kind = if is_use {
            self.bump();
            let tree = self.parse_use_tree()?;
            self.expect_semi()?;
            ItemKind::Use(tree)
        } else if self.check_fn_front_matter(true) {
            let defaultness = take_default();
            ItemKind::Fn(Box::new(self.parse_fn(attrs, context, lo, defaultness)?))
        } else if self.eat_keyword(kw::Extern) {
            if self.eat_keyword(kw::Crate) {
                self.parse_item_extern_crate()?
            } else {
                self.parse_item_foreign_mod(attrs, Safety::Default)?
            }
        } else if self.is_unsafe_foreign_mod() {
            let safety = self.parse_safety();
            self.expect_keyword(kw::Extern)?;
            self.parse_item_foreign_mod(attrs, safety)?
        } else if self.is_static_item() {
            self.parse_static_item()?
        } else if self.is_trait_item() {
            self.parse_item_trait(attrs)?
        } else if self.is_impl_item() {
            ItemKind::Impl(self.parse_item_impl(attrs, take_default())?)
        } else if context != ItemContext::Stmt && self.check_inline_const(0) {
            self.bump();
            let const_span = self.prev_token.span;
            let block = self.parse_block()?;
            let span = const_span.to(block.span);
            ItemKind::ConstBlock(ConstBlockItem { span, block })
        } else if let Const::Yes(_) = self.parse_constness() {
            ItemKind::Const(Box::new(self.parse_const_item(take_default(), false)?))
        } else if self.is_reuse_item() {
            take_default();
            self.skip_delegation()?;
            ItemKind::Delegation
        } else if self.check_keyword(kw::Mod)
            || self.check_keyword(kw::Unsafe) && self.is_keyword_ahead(1, &[kw::Mod])
        {
            self.parse_item_mod(attrs)?
        } else if self.check_keyword(kw::Type) && self.is_keyword_ahead(1, &[kw::Const]) {
            self.bump();
            self.bump();
            ItemKind::Const(Box::new(self.parse_const_item(take_default(), true)?))
        } else if self.eat_keyword(kw::Type) {
            ItemKind::TyAlias(Box::new(self.parse_type_alias(take_default())?))
        } else if self.eat_keyword(kw::Enum) {
            let ident = self.parse_ident()?;
            let mut generics = self.parse_generics()?;
            generics.where_clause = self.parse_where_clause()?;
            self.expect(TokenKind::OpenBrace)?;
            let (variants, _) =
                self.parse_comma_seq_to_end(TokenKind::CloseBrace, Self::parse_enum_variant)?;
            ItemKind::Enum(ident, generics, EnumDef { variants })
        } else if self.eat_keyword(kw::Struct) {
            self.parse_item_struct()?
        } else if self.is_kw_followed_by_ident(kw::Union) {
            self.bump();
            let ident = self.parse_ident()?;
            let mut generics = self.parse_generics()?;
            generics.where_clause = self.parse_where_clause()?;
            ItemKind::Union(ident, generics, self.parse_record_struct_body()?)
        } else if self.eat_keyword(kw::Macro) {
            self.parse_item_decl_macro()?
        } else if self.is_macro_rules_item() {
            self.bump();
            self.bump();
            let ident = self.parse_ident()?;
            let body = self.parse_delim_args()?;
            self.expect_semi_after_macro(&body)?;
            ItemKind::MacroDef(
                ident,
                MacroDef {
                    body,
                    macro_rules: true,
                    has_args: false,
                },
            )
        } else if context != ItemContext::Stmt && self.check_path() {
            let path = self.parse_path(PathStyle::Mod)?;
            self.expect(TokenKind::Bang)?;
            let args = self.parse_delim_args()?;
            self.expect_semi_after_macro(&args)?;
            ItemKind::MacCall(Box::new(MacCall { path, args }))
        } else {
            return Ok(None);
        };
        Ok(Some(kind))
    }

    fn expect_semi_after_macro(&mut self, args: &DelimArgs) -> PResult<()> {
        if args.need_semicolon() {
            self.expect_semi()
        } else {
            Ok(())
        }
    }

    /// Items that begin with a word that could begin a path as well.
    pub(super) fn is_path_start_item(&self) -> bool {
        self.is_kw_followed_by_ident(kw::Union)
            || self.is_reuse_item()
            || self.is_trait_item()
            || self.check_keyword(kw::Async) && self.is_keyword_ahead(1, &[kw::Fn])
            || self.is_macro_rules_item()
    }

    fn is_macro_rules_item(&self) -> bool {
        self.check_keyword(kw::MacroRules)
            && self.look_ahead(1, |t| *t == TokenKind::Bang)
            && self.look_ahead(2, Token::is_ident)
    }

    fn is_reuse_item(&self) -> bool {
        self.check_keyword(kw::Reuse)
            && self.look_ahead(1, |t| {
                t.is_path_start(self.edition()) && *t != TokenKind::PathSep
            })
    }

    fn is_unsafe_foreign_mod(&self) -> bool {
        let brace = if self.is_string_literal_ahead(2) {
            3
        } else {
            2
        };
        self.check_keyword(kw::Unsafe)
            && self.is_keyword_ahead(1, &[kw::Extern])
            && self.look_ahead(brace, |t| *t == TokenKind::OpenBrace)
    }

    fn is_static_item(&self) -> bool {
        if self.check_keyword(kw::Static) {
            !self.is_keyword_ahead(1, &[kw::Move, kw::Use])
                && self.look_ahead(1, |t| !matches!(t.kind, TokenKind::Or | TokenKind::OrOr))
        } else {
            self.is_keyword_ahead(0, &[kw::Unsafe, kw::Safe])
                && self.is_keyword_ahead(1, &[kw::Static])
        }
    }

    fn is_trait_item(&self) -> bool {
        let follows = |start: usize| {
            TRAIT_PREFIXES.iter().any(|prefix| {
                prefix
                    .iter()
                    .enumerate()
                    .all(|(i, kw)| self.is_keyword_ahead(start + i, &[*kw]))
            })
        };
        if self.check_keyword(kw::Impl) && self.look_ahead(1, |t| *t == TokenKind::OpenParen) {
            return self.is_keyword_ahead(2, &[kw::In])
                || self.is_keyword_ahead(2, &[kw::Crate, kw::SelfLower, kw::Super])
                    && self.look_ahead(3, |t| *t == TokenKind::CloseParen)
                    && follows(4);
        }
        follows(0)
    }

    fn is_impl_item(&self) -> bool {
        let mut n = 0;
        while n < 2 && self.is_keyword_ahead(n, &[kw::Const, kw::Unsafe]) {
            n += 1;
        }
        self.is_keyword_ahead(n, &[kw::Impl])
    }

    pub(super) fn check_fn_front_matter(&self, check_pub: bool) -> bool {
        let is_qualifier = |t: &Token| {
            t.non_raw_name().is_some_and(|n| {
                matches!(
                    n,
                    kw::Gen | kw::Const | kw::Async | kw::Unsafe | kw::Safe | kw::Extern
                ) || check_pub && n == kw::Pub
            })
        };
        if self.check_keyword(kw::Fn) {
            return true;
        }
        if !is_qualifier(&self.token) {
            return false;
        }
        self.look_ahead(1, |t| {
            t.is_keyword(kw::Fn)
                || is_qualifier(t)
                    && t.is_reserved_ident(self.edition())
                    && !self.is_unsafe_foreign_mod()
                    && !self.is_async_gen_block()
                    && !self.is_keyword_ahead(2, &[kw::Auto, kw::Trait, kw::Impl])
        }) || self.check_keyword(kw::Extern)
            && self.is_string_literal_ahead(1)
            && self.is_keyword_ahead(2, &[kw::Fn])
    }

    pub(super) fn parse_fn_front_matter(&mut self) -> PResult<FnHeader> {
        let constness = self.parse_constness();
        let coroutine_marker = self.parse_coroutine_marker();
        let safety = self.parse_safety();
        let ext = self.parse_extern();
        self.expect_keyword(kw::Fn)?;
        Ok(FnHeader {
            constness,
            coroutine_marker,
            safety,
            ext,
        })
    }

    fn parse_fn(
        &mut self,
        attrs: &mut AttrVec,
        context: ItemContext,
        sig_lo: Span,
        defaultness: Defaultness,
    ) -> PResult<Fn> {
        let header = self.parse_fn_front_matter()?;
        let ident = self.parse_ident()?;
        let mut generics = self.parse_generics()?;
        let edition = self.edition();
        let decl = self.parse_fn_decl(
            |t| {
                *t != TokenKind::DotDotDot
                    && (context != ItemContext::Trait || edition >= Edition::Edition2018)
            },
            true,
        )?;
        generics.where_clause = self.parse_where_clause()?;
        let mut sig_hi = self.prev_token.span;
        self.skip_contract(attrs)?;
        let body = if self.eat(TokenKind::Semi) {
            sig_hi = self.prev_token.span;
            None
        } else {
            let (inner_attrs, body) = self.parse_inner_attrs_and_block()?;
            attrs.extend(inner_attrs);
            Some(body)
        };
        Ok(Fn {
            defaultness,
            ident,
            generics,
            sig: FnSig {
                header,
                decl,
                span: sig_lo.to(sig_hi),
            },
            body,
        })
    }

    /// `contract_requires { .. } contract_ensures { .. }`. These functions stay as they are.
    fn skip_contract(&mut self, attrs: &mut AttrVec) -> PResult<()> {
        for name in ["contract_requires", "contract_ensures"] {
            let is_name = matches!(self.token.kind, TokenKind::Ident(..))
                && self.buf.text(self.token.span) == name;
            if !is_name {
                continue;
            }
            let span = self.token.span;
            self.bump();
            self.parse_expr()?;
            attrs.push(Attribute {
                kind: AttrKind::Keep,
                style: AttrStyle::Outer,
                span: span.shrink_to_lo(),
            });
        }
        Ok(())
    }

    /// Parameters and return type. `needs_name` tells from the first token of a parameter
    /// whether it may not be only a type.
    pub(super) fn parse_fn_decl(
        &mut self,
        needs_name: impl std::ops::Fn(&Token) -> bool,
        ret_allow_plus: bool,
    ) -> PResult<Box<FnDecl>> {
        let mut is_first = true;
        let (inputs, _) = self.parse_paren_comma_seq(|p| {
            let param = p.parse_param(&needs_name, is_first);
            is_first = false;
            param
        })?;
        let output = self.parse_ret_ty(ret_allow_plus)?;
        Ok(Box::new(FnDecl { inputs, output }))
    }

    fn parse_param(
        &mut self,
        needs_name: impl std::ops::Fn(&Token) -> bool,
        is_first: bool,
    ) -> PResult<Param> {
        let lo = self.token.span;
        let attrs = self.parse_outer_attributes()?;
        if let Some(param) = self.parse_self_param()? {
            return if is_first {
                Ok(Param { attrs, ..param })
            } else {
                self.error_at("unexpected `self` parameter in function", param.span)
            };
        }
        let (pat, ty) = if needs_name(&self.token) || self.is_named_param() {
            let pat = self.parse_pat_before_ty()?;
            self.expect(TokenKind::Colon)?;
            (pat, self.parse_ty_for_param()?)
        } else {
            let ty = self.parse_ty_for_param()?;
            if !matches!(self.token.kind, TokenKind::Comma | TokenKind::CloseParen) {
                return self.unexpected("`,` or `)`");
            }
            let pat = Pat {
                kind: PatKind::Missing,
                span: ty.span,
            };
            (Box::new(pat), ty)
        };
        Ok(Param {
            attrs,
            pat,
            ty,
            span: lo.to(self.prev_token.span),
        })
    }

    fn is_named_param(&self) -> bool {
        let n = usize::from(
            matches!(self.token.kind, TokenKind::And | TokenKind::AndAnd)
                || self.check_keyword(kw::Mut),
        );
        self.look_ahead(n, Token::is_ident) && self.look_ahead(n + 1, |t| *t == TokenKind::Colon)
    }

    fn parse_self_param(&mut self) -> PResult<Option<Param>> {
        let is_self = |p: &Self, n: usize| {
            p.is_keyword_ahead(n, &[kw::SelfLower])
                && p.look_ahead(n + 1, |t| *t != TokenKind::PathSep)
        };
        let lo = self.token.span;
        let implicit = |p: &Self, ident: Ident| p.mk_ty(ident.span, TyKind::ImplicitSelf);
        if self.check(TokenKind::And) {
            let mut n = 1 + usize::from(self.look_ahead(1, Token::is_lifetime));
            if self.is_keyword_ahead(n, &[kw::Pin]) {
                n += 1;
                if !self.look_ahead(n, Token::is_mutability) {
                    return Ok(None);
                }
                n += 1;
            } else if self.is_keyword_ahead(n, &[kw::Mut]) {
                n += 1;
            }
            if !is_self(self, n) {
                return Ok(None);
            }
            self.bump();
            let lifetime = self.eat_lifetime();
            let (pinned, mutbl) = self.parse_pin_and_mut();
            let ident = self.parse_path_segment_ident()?;
            let span = lo.to(ident.span);
            let inner = implicit(self, ident);
            let kind = match pinned {
                Pinnedness::Not => TyKind::Ref(lifetime, inner, mutbl),
                Pinnedness::Pinned => TyKind::PinnedRef(lifetime, inner, mutbl),
            };
            let ty = self.mk_ty(span, kind);
            return Ok(Some(self_param(span, ident, Mutability::Not, ty)));
        }
        let is_mut = self.check_keyword(kw::Mut);
        if !is_self(self, usize::from(is_mut)) {
            return Ok(None);
        }
        let mutbl = self.parse_mutability();
        let ident = self.parse_path_segment_ident()?;
        let span = lo.to(ident.span);
        let ty = if self.eat(TokenKind::Colon) {
            self.parse_ty()?
        } else {
            implicit(self, ident)
        };
        Ok(Some(self_param(span, ident, mutbl, ty)))
    }

    fn parse_item_extern_crate(&mut self) -> PResult<ItemKind> {
        let name = if self.check_keyword(kw::SelfLower) {
            self.parse_path_segment_ident()?
        } else {
            self.parse_ident()?
        };
        let rename = self.parse_rename()?;
        self.expect_semi()?;
        Ok(match rename {
            Some(rename) => ItemKind::ExternCrate(Some(name.name), rename),
            None => ItemKind::ExternCrate(None, name),
        })
    }

    /// After the `extern`.
    fn parse_item_foreign_mod(&mut self, attrs: &mut AttrVec, safety: Safety) -> PResult<ItemKind> {
        let extern_span = self.prev_token.span;
        let abi = self.parse_abi();
        let items = self.parse_item_list(attrs, Self::parse_foreign_item)?;
        Ok(ItemKind::ForeignMod(ForeignMod {
            extern_span,
            safety,
            abi,
            items,
        }))
    }

    fn parse_foreign_item(&mut self) -> PResult<Box<ForeignItem>> {
        let item = self.parse_item_in(ItemContext::Foreign)?;
        let kind = match item.kind {
            ItemKind::Static(item) => ForeignItemKind::Static(item),
            ItemKind::Fn(item) => ForeignItemKind::Fn(item),
            ItemKind::TyAlias(item) => ForeignItemKind::TyAlias(item),
            ItemKind::MacCall(mac) => ForeignItemKind::MacCall(mac),
            _ => return self.error_at("item is not supported in `extern` blocks", item.span),
        };
        Ok(Box::new(Item {
            attrs: item.attrs,
            span: item.span,
            vis: item.vis,
            kind,
        }))
    }

    fn parse_assoc_item(&mut self, context: ItemContext) -> PResult<Box<AssocItem>> {
        let item = self.parse_item_in(context)?;
        let kind = match item.kind {
            ItemKind::Const(item) => AssocItemKind::Const(item),
            ItemKind::Fn(item) => AssocItemKind::Fn(item),
            ItemKind::TyAlias(item) => AssocItemKind::Type(item),
            ItemKind::MacCall(mac) => AssocItemKind::MacCall(mac),
            ItemKind::Delegation => AssocItemKind::Delegation,
            _ => {
                return self.error_at("item is not supported in `trait`s or `impl`s", item.span);
            }
        };
        Ok(Box::new(Item {
            attrs: item.attrs,
            span: item.span,
            vis: item.vis,
            kind,
        }))
    }

    /// `{ .. }`; its inner attributes go to `attrs`.
    fn parse_item_list<T>(
        &mut self,
        attrs: &mut AttrVec,
        mut parse: impl FnMut(&mut Self) -> PResult<T>,
    ) -> PResult<Vec<T>> {
        self.expect(TokenKind::OpenBrace)?;
        attrs.extend(self.parse_inner_attributes()?);
        let mut items = Vec::new();
        while !self.eat(TokenKind::CloseBrace) {
            items.push(parse(self)?);
        }
        Ok(items)
    }

    fn parse_static_item(&mut self) -> PResult<ItemKind> {
        let safety = self.parse_safety();
        self.expect_keyword(kw::Static)?;
        let mutability = self.parse_mutability();
        let ident = self.parse_ident()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_ty()?;
        let expr = self.parse_initializer()?;
        self.expect_semi()?;
        Ok(ItemKind::Static(Box::new(StaticItem {
            ident,
            ty,
            safety,
            mutability,
            expr,
        })))
    }

    /// `= value` or nothing.
    fn parse_initializer(&mut self) -> PResult<Option<Box<Expr>>> {
        if self.eat(TokenKind::Eq) {
            self.parse_expr().map(Some)
        } else {
            Ok(None)
        }
    }

    /// After the `const`.
    fn parse_const_item(&mut self, defaultness: Defaultness, is_type: bool) -> PResult<ConstItem> {
        let ident = self.parse_ident_or_underscore()?;
        let mut generics = self.parse_generics()?;
        self.expect(TokenKind::Colon)?;
        let ty = self.parse_ty()?;
        let before = self.parse_where_clause()?;
        let body = self.parse_initializer()?;
        let after = self.parse_where_clause()?;
        if before.has_where_token && (after.has_where_token || body.is_some()) {
            return self.error_at(
                "where clauses are not allowed before const item bodies",
                before.span,
            );
        }
        generics.where_clause = if after.has_where_token { after } else { before };
        self.expect_semi()?;
        Ok(ConstItem {
            defaultness,
            is_type,
            ident,
            generics,
            ty,
            body,
        })
    }

    fn parse_type_alias(&mut self, defaultness: Defaultness) -> PResult<TyAlias> {
        let ident = self.parse_ident()?;
        let mut generics = self.parse_generics()?;
        let bounds = if self.eat(TokenKind::Colon) {
            self.parse_generic_bounds()?
        } else {
            Vec::new()
        };
        generics.where_clause = self.parse_where_clause()?;
        let ty = if self.eat(TokenKind::Eq) {
            Some(self.parse_ty()?)
        } else {
            None
        };
        let after_where_clause = self.parse_where_clause()?;
        self.expect_semi()?;
        Ok(TyAlias {
            defaultness,
            ident,
            generics,
            after_where_clause,
            bounds,
            ty,
        })
    }

    fn parse_item_trait(&mut self, attrs: &mut AttrVec) -> PResult<ItemKind> {
        let impl_restriction = self.parse_keyword_restriction(kw::Impl)?;
        let constness = self.parse_constness();
        let safety = self.parse_safety();
        let is_auto = if self.eat_keyword(kw::Auto) {
            IsAuto::Yes
        } else {
            IsAuto::No
        };
        self.expect_keyword(kw::Trait)?;
        let ident = self.parse_ident()?;
        let mut generics = self.parse_generics()?;
        let had_colon = self.eat(TokenKind::Colon);
        let mut bounds = if had_colon {
            self.parse_generic_bounds()?
        } else {
            Vec::new()
        };
        if self.check(TokenKind::Eq) {
            if had_colon || is_auto == IsAuto::Yes || safety != Safety::Default {
                return self.unexpected("`{` or `where`");
            }
            self.bump();
            bounds = self.parse_generic_bounds()?;
            generics.where_clause = self.parse_where_clause()?;
            self.expect_semi()?;
            return Ok(ItemKind::TraitAlias(Box::new(TraitAlias {
                constness,
                ident,
                generics,
                bounds,
            })));
        }
        generics.where_clause = self.parse_where_clause()?;
        let items = self.parse_item_list(attrs, |p| p.parse_assoc_item(ItemContext::Trait))?;
        Ok(ItemKind::Trait(Box::new(Trait {
            impl_restriction,
            constness,
            safety,
            is_auto,
            ident,
            generics,
            bounds,
            items,
        })))
    }

    fn parse_item_impl(&mut self, attrs: &mut AttrVec, defaultness: Defaultness) -> PResult<Impl> {
        let lo = self.token.span;
        // `impl const Trait for T` is the old order; `const impl Trait for T` the new one.
        let mut constness = self.parse_constness();
        let safety = self.parse_safety();
        self.expect_keyword(kw::Impl)?;
        let mut generics = if self.choose_generics_over_qpath(0) {
            self.parse_generics()?
        } else {
            self.empty_generics()
        };
        if constness == Const::No {
            constness = self.parse_constness();
        }
        let is_negative =
            self.check(TokenKind::Bang) && self.look_ahead(1, |t| t.can_begin_type(self.edition()));
        let polarity = if is_negative {
            self.bump();
            ImplPolarity::Negative(self.prev_token.span)
        } else {
            ImplPolarity::Positive
        };
        let first = self.parse_ty()?;
        let second = if self.eat_keyword(kw::For) {
            Some(self.parse_ty()?)
        } else {
            None
        };
        generics.where_clause = self.parse_where_clause()?;
        let items = self.parse_item_list(attrs, |p| p.parse_assoc_item(ItemContext::Impl))?;
        let (of_trait, self_ty) = match second {
            Some(self_ty) => {
                let TyKind::Path(None, path) = first.kind else {
                    return self.error_at("expected a trait, found type", first.span);
                };
                let header = TraitImplHeader {
                    defaultness,
                    safety,
                    polarity,
                    trait_ref: TraitRef { path },
                };
                (Some(Box::new(header)), self_ty)
            }
            None => {
                if safety != Safety::Default || is_negative || defaultness != Defaultness::Implicit
                {
                    return self.error_at("inherent impls cannot have this modifier", lo);
                }
                (None, first)
            }
        };
        Ok(Impl {
            generics,
            constness,
            of_trait,
            self_ty,
            items,
        })
    }

    fn parse_item_mod(&mut self, attrs: &mut AttrVec) -> PResult<ItemKind> {
        let safety = self.parse_safety();
        self.expect_keyword(kw::Mod)?;
        let ident = self.parse_ident()?;
        if self.eat(TokenKind::Semi) {
            return Ok(ItemKind::Mod(safety, ident, ModKind::Unloaded));
        }
        self.expect(TokenKind::OpenBrace)?;
        let (inner_attrs, items, spans) = self.parse_mod(TokenKind::CloseBrace)?;
        attrs.extend(inner_attrs);
        let kind = ModKind::Loaded(items, Inline::Yes, spans);
        Ok(ItemKind::Mod(safety, ident, kind))
    }

    fn parse_enum_variant(&mut self) -> PResult<Variant> {
        let attrs = self.parse_outer_attributes()?;
        let lo = self.token.span;
        let vis = self.parse_visibility()?;
        let ident = self.parse_ident_or_underscore()?;
        let data = match self.token.kind {
            TokenKind::OpenBrace => self.parse_record_struct_body()?,
            TokenKind::OpenParen => VariantData::Tuple(self.parse_tuple_struct_body()?),
            _ => VariantData::Unit,
        };
        let disr_expr = if self.eat(TokenKind::Eq) {
            Some(self.parse_expr_anon_const()?)
        } else {
            None
        };
        Ok(Variant {
            attrs,
            span: lo.to(self.prev_token.span),
            vis,
            ident,
            data,
            disr_expr,
        })
    }

    fn parse_item_struct(&mut self) -> PResult<ItemKind> {
        let ident = self.parse_ident()?;
        let mut generics = self.parse_generics()?;
        let data = if self.check(TokenKind::OpenParen) {
            let fields = self.parse_tuple_struct_body()?;
            generics.where_clause = self.parse_where_clause()?;
            self.expect_semi()?;
            VariantData::Tuple(fields)
        } else {
            generics.where_clause = self.parse_where_clause()?;
            if self.eat(TokenKind::Semi) {
                VariantData::Unit
            } else {
                self.parse_record_struct_body()?
            }
        };
        Ok(ItemKind::Struct(ident, generics, data))
    }

    fn parse_record_struct_body(&mut self) -> PResult<VariantData> {
        self.expect(TokenKind::OpenBrace)?;
        let (fields, _) = self.parse_comma_seq_to_end(TokenKind::CloseBrace, |p| {
            let attrs = p.parse_outer_attributes()?;
            let lo = p.token.span;
            let vis = p.parse_visibility()?;
            let mut_restriction = p.parse_keyword_restriction(kw::Mut)?;
            let safety = if p.eat_keyword(kw::Unsafe) {
                Safety::Unsafe(p.prev_token.span)
            } else {
                Safety::Default
            };
            let ident = p.parse_ident()?;
            p.expect(TokenKind::Colon)?;
            let ty = p.parse_ty()?;
            let default = if p.eat(TokenKind::Eq) {
                Some(p.parse_expr_anon_const()?)
            } else {
                None
            };
            Ok(FieldDef {
                attrs,
                span: lo.to(p.prev_token.span),
                vis,
                mut_restriction,
                safety,
                ident: Some(ident),
                ty,
                default,
            })
        })?;
        Ok(VariantData::Struct { fields })
    }

    fn parse_tuple_struct_body(&mut self) -> PResult<Vec<FieldDef>> {
        let (fields, _) = self.parse_paren_comma_seq(|p| {
            let attrs = p.parse_outer_attributes()?;
            let lo = p.token.span;
            let vis = p.parse_visibility()?;
            let mut_restriction = p.parse_keyword_restriction(kw::Mut)?;
            let ty = p.parse_ty()?;
            let span = lo.to(ty.span);
            let default = if p.eat(TokenKind::Eq) {
                Some(p.parse_expr_anon_const()?)
            } else {
                None
            };
            Ok(FieldDef {
                attrs,
                span,
                vis,
                mut_restriction,
                safety: Safety::Default,
                ident: None,
                ty,
                default,
            })
        })?;
        Ok(fields)
    }

    fn parse_use_tree(&mut self) -> PResult<UseTree> {
        let lo = self.token.span;
        let has_prefix = !matches!(self.token.kind, TokenKind::OpenBrace | TokenKind::Star)
            && !self.is_import_coupler();
        let prefix = if has_prefix {
            self.parse_path(PathStyle::Mod)?
        } else {
            let span = lo.shrink_to_lo();
            let segments = if self.check(TokenKind::PathSep) {
                Segments::One(PathSegment::path_root(span))
            } else {
                Segments::new()
            };
            Path { segments, span }
        };
        let kind = if !self.eat_path_sep() && has_prefix {
            UseTreeKind::Simple(self.parse_rename()?)
        } else if self.eat(TokenKind::Star) {
            UseTreeKind::Glob(self.prev_token.span)
        } else {
            let open = self.token.span;
            self.expect(TokenKind::OpenBrace)?;
            let (items, _) =
                self.parse_comma_seq_to_end(TokenKind::CloseBrace, Self::parse_use_tree)?;
            UseTreeKind::Nested {
                items,
                span: open.to(self.prev_token.span),
            }
        };
        Ok(UseTree { prefix, kind })
    }

    /// `macro name { .. }` or `macro name(..) { .. }`, after the `macro`.
    fn parse_item_decl_macro(&mut self) -> PResult<ItemKind> {
        let ident = self.parse_ident()?;
        let has_args = self.check(TokenKind::OpenParen);
        let mut body = self.parse_delim_args()?;
        if has_args {
            let rules = self.parse_delim_args()?;
            // Both parts are one body that begins and ends with nothing.
            body.dspan = DelimSpan {
                open: body.dspan.open.shrink_to_lo(),
                close: rules.dspan.close.shrink_to_hi(),
            };
            body.tokens.start -= 1;
            body.tokens.end = rules.tokens.end + 1;
            body.delim = rules.delim;
        }
        if body.delim != Delimiter::Brace {
            return self.unexpected("`{`");
        }
        Ok(ItemKind::MacroDef(
            ident,
            MacroDef {
                body,
                macro_rules: false,
                has_args,
            },
        ))
    }

    /// `reuse path::name { .. }`, `reuse path::{a, b};`, `reuse path::*;`
    fn skip_delegation(&mut self) -> PResult<()> {
        self.bump();
        let mut has_body = false;
        // Whether the last braces are an argument of `<..>`.
        let is_argument = |p: &Self| {
            matches!(
                p.token.kind,
                TokenKind::Gt | TokenKind::Shr | TokenKind::Comma
            )
        };
        while !has_body && !self.check(TokenKind::Semi) {
            if self.check(TokenKind::Eof) {
                return self.unexpected("`;`");
            }
            if self.token.kind.open_delim().is_some() {
                let is_list = self.prev_token == TokenKind::PathSep;
                has_body = !is_list && self.check(TokenKind::OpenBrace);
                self.parse_delim_args()?;
                has_body &= !is_argument(self);
            } else {
                self.bump();
            }
        }
        if !has_body {
            self.expect_semi()?;
        }
        Ok(())
    }
}

fn self_param(span: Span, ident: Ident, mutbl: Mutability, ty: Box<Ty>) -> Param {
    let kind = PatKind::Ident(BindingMode(ByRef::No, mutbl), ident, None);
    Param {
        attrs: AttrVec::new(),
        ty,
        pat: Box::new(Pat { kind, span }),
        span,
    }
}
