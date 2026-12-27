use super::super::ast::*;
use super::super::token::TokenKind;
use super::{PResult, Parser, PathStyle};

impl Parser {
    pub(super) fn parse_outer_attributes(&mut self) -> PResult<AttrVec> {
        let mut attrs = AttrVec::new();
        loop {
            match self.token.kind {
                TokenKind::Pound => {
                    let attr = self.parse_attribute()?;
                    if attr.style == AttrStyle::Inner {
                        return self
                            .error_at("an inner attribute is not permitted here", attr.span);
                    }
                    attrs.push(attr);
                }
                TokenKind::DocComment(kind, AttrStyle::Outer) => {
                    attrs.push(self.doc_comment(kind, AttrStyle::Outer));
                }
                TokenKind::DocComment(_, AttrStyle::Inner) => {
                    return self.error("expected outer doc comment");
                }
                _ => return Ok(attrs),
            }
        }
    }

    pub(super) fn parse_inner_attributes(&mut self) -> PResult<AttrVec> {
        let mut attrs = AttrVec::new();
        loop {
            match self.token.kind {
                TokenKind::Pound if self.look_ahead(1, |t| *t == TokenKind::Bang) => {
                    attrs.push(self.parse_attribute()?);
                }
                TokenKind::DocComment(kind, AttrStyle::Inner) => {
                    attrs.push(self.doc_comment(kind, AttrStyle::Inner));
                }
                _ => return Ok(attrs),
            }
        }
    }

    fn doc_comment(&mut self, kind: CommentKind, style: AttrStyle) -> Attribute {
        self.bump();
        Attribute {
            kind: AttrKind::DocComment(kind),
            style,
            span: self.prev_token.span,
        }
    }

    fn parse_attribute(&mut self) -> PResult<Attribute> {
        let lo = self.token.span;
        self.expect(TokenKind::Pound)?;
        let style = if self.eat(TokenKind::Bang) {
            AttrStyle::Inner
        } else {
            AttrStyle::Outer
        };
        self.expect(TokenKind::OpenBracket)?;
        let item = self.parse_attr_item()?;
        self.expect(TokenKind::CloseBracket)?;
        Ok(Attribute {
            kind: AttrKind::Normal(Box::new(item)),
            style,
            span: lo.to(self.prev_token.span),
        })
    }

    fn parse_attr_item(&mut self) -> PResult<AttrItem> {
        let lo = self.token.span;
        let unsafety = self.parse_unsafe_paren()?;
        let path = self.parse_path(PathStyle::Mod)?;
        let args = if self.token.kind.open_delim().is_some() {
            AttrArgs::Delimited(*self.parse_delim_args()?)
        } else if self.eat(TokenKind::Eq) {
            let eq_span = self.prev_token.span;
            let expr = self.parse_expr()?;
            AttrArgs::Eq { eq_span, expr }
        } else {
            AttrArgs::Empty
        };
        if unsafety != Safety::Default {
            self.expect(TokenKind::CloseParen)?;
        }
        Ok(AttrItem {
            unsafety,
            path,
            args,
            span: lo.to(self.prev_token.span),
        })
    }

    /// `unsafe(`
    fn parse_unsafe_paren(&mut self) -> PResult<Safety> {
        if !self.eat_keyword(kw::Unsafe) {
            return Ok(Safety::Default);
        }
        let span = self.prev_token.span;
        self.expect(TokenKind::OpenParen)?;
        Ok(Safety::Unsafe(span))
    }

    /// The arguments of an attribute as a list of meta items, up to the end.
    pub fn parse_meta_seq_top(&mut self) -> PResult<Vec<MetaItemInner>> {
        self.parse_comma_seq_to_end(TokenKind::Eof, Self::parse_meta_item_inner)
            .map(|(items, _)| items)
    }

    fn parse_meta_item_inner(&mut self) -> PResult<MetaItemInner> {
        if self.token.is_literal() || self.token.is_bool_lit() {
            self.parse_meta_item_lit().map(MetaItemInner::Lit)
        } else {
            self.parse_meta_item().map(MetaItemInner::MetaItem)
        }
    }

    fn parse_meta_item_lit(&mut self) -> PResult<MetaItemLit> {
        let span = self.token.span;
        let lit = self.parse_token_lit()?;
        if lit.suffix.is_some() {
            return self.error_at("suffixed literals are not allowed in attributes", span);
        }
        Ok(MetaItemLit { lit, span })
    }

    fn parse_meta_item(&mut self) -> PResult<MetaItem> {
        let lo = self.token.span;
        let unsafety = self.parse_unsafe_paren()?;
        let path = self.parse_path(PathStyle::Mod)?;
        let kind = if self.eat(TokenKind::Eq) {
            MetaItemKind::NameValue(self.parse_meta_item_lit()?)
        } else if self.check(TokenKind::OpenParen) {
            MetaItemKind::List(self.parse_paren_comma_seq(Self::parse_meta_item_inner)?.0)
        } else {
            MetaItemKind::Word
        };
        if unsafety != Safety::Default {
            self.expect(TokenKind::CloseParen)?;
        }
        Ok(MetaItem {
            unsafety,
            path,
            kind,
            span: lo.to(self.prev_token.span),
        })
    }
}

impl Attribute {
    /// The attribute as a meta item, `None` if it has another form.
    pub fn meta(&self) -> Option<MetaItem> {
        let item = self.get_normal_item()?;
        let kind = match &item.args {
            AttrArgs::Empty => MetaItemKind::Word,
            AttrArgs::Delimited(args) if args.delim == Delimiter::Parenthesis => {
                MetaItemKind::List(Parser::of_stream(&args.tokens).parse_meta_seq_top().ok()?)
            }
            AttrArgs::Delimited(_) => return None,
            AttrArgs::Eq { expr, .. } => match expr.kind {
                ExprKind::Lit(lit) if lit.suffix.is_none() => {
                    MetaItemKind::NameValue(MetaItemLit {
                        lit,
                        span: expr.span,
                    })
                }
                _ => return None,
            },
        };
        Some(MetaItem {
            unsafety: item.unsafety,
            path: item.path.clone(),
            kind,
            span: self.span,
        })
    }

    pub fn meta_item_list(&self) -> Option<Vec<MetaItemInner>> {
        match self.meta()?.kind {
            MetaItemKind::List(items) => Some(items),
            _ => None,
        }
    }
}
