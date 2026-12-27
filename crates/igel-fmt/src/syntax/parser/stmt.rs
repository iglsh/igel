use super::super::ast::*;
use super::super::token::TokenKind;
use super::expr::expr_requires_semi_to_be_stmt;
use super::item::ItemContext;
use super::{PResult, Parser, PathStyle, Restrictions};

impl Parser {
    pub fn parse_block(&mut self) -> PResult<Box<Block>> {
        let (attrs, block) = self.parse_inner_attrs_and_block()?;
        match attrs.first() {
            Some(attr) => self.error_at(
                "an inner attribute is not permitted in this block",
                attr.span,
            ),
            None => Ok(block),
        }
    }

    pub(super) fn parse_inner_attrs_and_block(&mut self) -> PResult<(AttrVec, Box<Block>)> {
        self.parse_block_common(self.token.span, BlockCheckMode::Default)
    }

    pub(super) fn parse_block_common(
        &mut self,
        lo: Span,
        rules: BlockCheckMode,
    ) -> PResult<(AttrVec, Box<Block>)> {
        self.expect(TokenKind::OpenBrace)?;
        let attrs = self.parse_inner_attributes()?;
        let mut stmts = Vec::new();
        while !self.eat(TokenKind::CloseBrace) {
            stmts.push(self.parse_full_stmt()?);
        }
        let span = lo.to(self.prev_token.span);
        Ok((attrs, Box::new(Block { stmts, rules, span })))
    }

    /// A statement without its `;`.
    pub fn parse_stmt(&mut self) -> PResult<Stmt> {
        let attrs = self.parse_outer_attributes()?;
        let lo = self.token.span;
        let is_super_let = self.check_keyword(kw::Super) && self.is_keyword_ahead(1, &[kw::Let]);
        if is_super_let || self.check_keyword(kw::Let) {
            let super_ = is_super_let.then_some(lo);
            if is_super_let {
                self.bump();
            }
            self.bump();
            let local = self.parse_local(super_, attrs)?;
            return Ok(Stmt {
                span: lo.to(self.prev_token.span),
                kind: StmtKind::Let(local),
            });
        }
        if self.check_path() && !self.token.is_qpath_start() && !self.is_path_start_item() {
            return self.parse_stmt_path_start(lo, attrs);
        }
        let attrs = match self.parse_item_common(attrs, ItemContext::Stmt)? {
            Ok(item) => {
                return Ok(Stmt {
                    span: lo.to(item.span),
                    kind: StmtKind::Item(Box::new(item)),
                });
            }
            Err(attrs) => attrs,
        };
        if self.eat(TokenKind::Semi) {
            if let Some(attr) = attrs.first() {
                return self.error_at("expected a statement after the attribute", attr.span);
            }
            return Ok(Stmt {
                kind: StmtKind::Empty,
                span: lo,
            });
        }
        let expr = self.parse_expr_res_after_attrs(Restrictions::STMT_EXPR, attrs)?;
        Ok(Stmt {
            span: lo.to(expr.span),
            kind: StmtKind::Expr(expr),
        })
    }

    fn parse_stmt_path_start(&mut self, lo: Span, attrs: AttrVec) -> PResult<Stmt> {
        let path = self.parse_path(PathStyle::Expr)?;
        if self.eat(TokenKind::Bang) {
            return self.parse_stmt_mac(lo, attrs, path);
        }
        let expr = if self.check(TokenKind::OpenBrace) {
            self.parse_expr_struct(None, path)?
        } else {
            self.mk_expr(path.span, ExprKind::Path(None, path))
        };
        let expr = self.parse_stmt_dot_or_call(Restrictions::STMT_EXPR, attrs, expr, lo)?;
        let expr = self.parse_stmt_assoc_rest(Restrictions::STMT_EXPR, expr)?;
        Ok(Stmt {
            span: lo.to(self.prev_token.span),
            kind: StmtKind::Expr(expr),
        })
    }

    /// After the `!`.
    fn parse_stmt_mac(&mut self, lo: Span, attrs: AttrVec, path: Path) -> PResult<Stmt> {
        let args = self.parse_delim_args()?;
        let hi = self.prev_token.span;
        let style = if args.delim == Delimiter::Brace {
            MacStmtStyle::Braces
        } else {
            MacStmtStyle::NoBraces
        };
        let mac = Box::new(MacCall { path, args });
        let ends_here = style == MacStmtStyle::Braces
            && !matches!(self.token.kind, TokenKind::Dot | TokenKind::Question)
            || matches!(self.token.kind, TokenKind::Semi | TokenKind::Eof);
        let kind = if ends_here {
            StmtKind::MacCall(Box::new(MacCallStmt { mac, style, attrs }))
        } else {
            let r = self.restrictions;
            let expr = self.mk_expr(lo.to(hi), ExprKind::MacCall(mac));
            let expr = self.parse_stmt_dot_or_call(r, attrs, expr, lo)?;
            StmtKind::Expr(self.parse_stmt_assoc_rest(r, expr)?)
        };
        Ok(Stmt {
            kind,
            span: lo.to(hi),
        })
    }

    /// After the `let`.
    fn parse_local(&mut self, super_: Option<Span>, attrs: AttrVec) -> PResult<Box<Local>> {
        let lo = super_.unwrap_or(self.prev_token.span);
        let pat = self.parse_pat_before_ty()?;
        let mut colon_sp = None;
        let mut ty = None;
        if self.eat(TokenKind::Colon) {
            colon_sp = Some(self.prev_token.span);
            ty = Some(self.parse_ty()?);
        }
        let kind = if !self.eat(TokenKind::Eq) {
            LocalKind::Decl
        } else {
            let init = self.parse_expr()?;
            let init_end = self.prev_token;
            if self.eat_keyword(kw::Else) {
                if init_end == TokenKind::CloseBrace && ends_with_brace(&init) {
                    return self.error_at(
                        "right curly brace before `else` in a `let...else`",
                        init.span,
                    );
                }
                if let ExprKind::Binary(op, ..) = &init.kind
                    && matches!(op.node, BinOpKind::And | BinOpKind::Or)
                {
                    return self.error_at(
                        "a `&&` or `||` cannot be assigned in `let...else`",
                        init.span,
                    );
                }
                LocalKind::InitElse(init, self.parse_block()?)
            } else {
                LocalKind::Init(init)
            }
        };
        let hi = if self.check(TokenKind::Semi) {
            self.token.span
        } else {
            self.prev_token.span
        };
        Ok(Box::new(Local {
            super_,
            pat,
            ty,
            kind,
            span: lo.to(hi),
            colon_sp,
            attrs,
        }))
    }

    /// A statement with its `;`.
    pub(super) fn parse_full_stmt(&mut self) -> PResult<Stmt> {
        let mut stmt = self.parse_stmt()?;
        stmt.kind = match stmt.kind {
            StmtKind::Expr(expr) => {
                let ends_block = self.check(TokenKind::CloseBrace) || self.check(TokenKind::Eof);
                if self.eat(TokenKind::Semi) {
                    StmtKind::Semi(expr)
                } else if ends_block || !expr_requires_semi_to_be_stmt(&expr) {
                    StmtKind::Expr(expr)
                } else {
                    return self.unexpected("`;` or `}`");
                }
            }
            StmtKind::MacCall(mut mac) => {
                if self.eat(TokenKind::Semi) {
                    mac.style = MacStmtStyle::Semicolon;
                }
                StmtKind::MacCall(mac)
            }
            StmtKind::Let(local) => {
                self.expect_semi()?;
                StmtKind::Let(local)
            }
            kind => kind,
        };
        stmt.span = stmt.span.to(self.prev_token.span);
        Ok(stmt)
    }
}

/// Whether the expression ends with the `}` of something other than a macro's own block.
fn ends_with_brace(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Block(..)
        | ExprKind::If(..)
        | ExprKind::Match(..)
        | ExprKind::Loop(..)
        | ExprKind::While(..)
        | ExprKind::ForLoop(..)
        | ExprKind::Struct(..)
        | ExprKind::TryBlock(..)
        | ExprKind::Gen(..)
        | ExprKind::ConstBlock(..) => true,
        ExprKind::MacCall(mac) => mac.args.delim == Delimiter::Brace,
        ExprKind::Binary(_, _, e)
        | ExprKind::Assign(_, e, _)
        | ExprKind::AssignOp(_, _, e)
        | ExprKind::Unary(_, e)
        | ExprKind::AddrOf(_, _, e)
        | ExprKind::Range(_, Some(e), _)
        | ExprKind::Ret(Some(e))
        | ExprKind::Break(_, Some(e)) => ends_with_brace(e),
        ExprKind::Closure(c) => ends_with_brace(&c.body),
        _ => false,
    }
}
