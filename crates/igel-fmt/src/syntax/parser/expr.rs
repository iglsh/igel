use super::super::ast::*;
use super::super::span::{BytePos, respan};
use super::super::symbol::Edition;
use super::super::token::{Lit, LitKind, Token, TokenKind};
use super::{PResult, Parser, PathStyle, Restrictions};

#[derive(Clone, Copy, PartialEq)]
enum AssocOp {
    Binary(BinOpKind),
    AssignOp(AssignOpKind),
    Assign,
    Cast,
    Range(RangeLimits),
}

impl AssocOp {
    fn from_token(token: &Token) -> Option<AssocOp> {
        use AssocOp::{AssignOp, Binary, Range};
        Some(match token.kind {
            TokenKind::ShlEq => AssignOp(AssignOpKind::ShlAssign),
            TokenKind::ShrEq => AssignOp(AssignOpKind::ShrAssign),
            TokenKind::StarEq => AssignOp(AssignOpKind::MulAssign),
            TokenKind::SlashEq => AssignOp(AssignOpKind::DivAssign),
            TokenKind::PercentEq => AssignOp(AssignOpKind::RemAssign),
            TokenKind::PlusEq => AssignOp(AssignOpKind::AddAssign),
            TokenKind::MinusEq => AssignOp(AssignOpKind::SubAssign),
            TokenKind::CaretEq => AssignOp(AssignOpKind::BitXorAssign),
            TokenKind::AndEq => AssignOp(AssignOpKind::BitAndAssign),
            TokenKind::OrEq => AssignOp(AssignOpKind::BitOrAssign),
            TokenKind::Eq => AssocOp::Assign,
            TokenKind::Star => Binary(BinOpKind::Mul),
            TokenKind::Slash => Binary(BinOpKind::Div),
            TokenKind::Percent => Binary(BinOpKind::Rem),
            TokenKind::Plus => Binary(BinOpKind::Add),
            TokenKind::Minus => Binary(BinOpKind::Sub),
            TokenKind::Shl => Binary(BinOpKind::Shl),
            TokenKind::Shr => Binary(BinOpKind::Shr),
            TokenKind::And => Binary(BinOpKind::BitAnd),
            TokenKind::Caret => Binary(BinOpKind::BitXor),
            TokenKind::Or => Binary(BinOpKind::BitOr),
            TokenKind::Lt => Binary(BinOpKind::Lt),
            TokenKind::Le => Binary(BinOpKind::Le),
            TokenKind::Ge => Binary(BinOpKind::Ge),
            TokenKind::Gt => Binary(BinOpKind::Gt),
            TokenKind::EqEq => Binary(BinOpKind::Eq),
            TokenKind::Ne => Binary(BinOpKind::Ne),
            TokenKind::AndAnd => Binary(BinOpKind::And),
            TokenKind::OrOr => Binary(BinOpKind::Or),
            TokenKind::DotDot => Range(RangeLimits::HalfOpen),
            TokenKind::DotDotEq => Range(RangeLimits::Closed),
            _ if token.is_keyword(kw::As) => AssocOp::Cast,
            _ => return None,
        })
    }

    fn precedence(self) -> ExprPrecedence {
        match self {
            AssocOp::Binary(op) => op.precedence(),
            AssocOp::Assign | AssocOp::AssignOp(_) => ExprPrecedence::Assign,
            AssocOp::Cast => ExprPrecedence::Cast,
            AssocOp::Range(_) => ExprPrecedence::Range,
        }
    }

    fn is_assign_like(self) -> bool {
        matches!(self, AssocOp::Assign | AssocOp::AssignOp(_))
    }
}

/// The weakest operator to take.
#[derive(Clone, Copy)]
enum MinPrec {
    Any,
    AtLeast(ExprPrecedence),
    Above(ExprPrecedence),
}

impl MinPrec {
    fn admits(self, prec: ExprPrecedence) -> bool {
        match self {
            MinPrec::Any => true,
            MinPrec::AtLeast(min) => prec >= min,
            MinPrec::Above(min) => prec > min,
        }
    }
}

/// Whether the expression is a statement without a `;`.
pub(super) fn expr_is_complete(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::If(..)
            | ExprKind::Match(..)
            | ExprKind::Block(..)
            | ExprKind::While(..)
            | ExprKind::Loop(..)
            | ExprKind::ForLoop(..)
            | ExprKind::TryBlock(..)
            | ExprKind::ConstBlock(..)
    )
}

pub fn expr_requires_semi_to_be_stmt(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::MacCall(mac) => mac.args.delim != Delimiter::Brace,
        _ => !expr_is_complete(expr),
    }
}

impl Parser {
    pub(super) fn mk_expr(&self, span: Span, kind: ExprKind) -> Box<Expr> {
        self.mk_expr_with_attrs(span, kind, AttrVec::new())
    }

    fn mk_expr_with_attrs(&self, span: Span, kind: ExprKind, attrs: AttrVec) -> Box<Expr> {
        Box::new(Expr { kind, span, attrs })
    }

    pub fn parse_expr(&mut self) -> PResult<Box<Expr>> {
        self.parse_expr_res(Restrictions::NONE)
    }

    pub(super) fn parse_expr_anon_const(&mut self) -> PResult<AnonConst> {
        self.parse_expr().map(|value| AnonConst { value })
    }

    fn with_res<T>(
        &mut self,
        restrictions: Restrictions,
        f: impl FnOnce(&mut Self) -> PResult<T>,
    ) -> PResult<T> {
        let old = std::mem::replace(&mut self.restrictions, restrictions);
        let result = f(self);
        self.restrictions = old;
        result
    }

    pub(super) fn parse_expr_res(&mut self, r: Restrictions) -> PResult<Box<Expr>> {
        let attrs = self.parse_outer_attributes()?;
        self.parse_expr_res_after_attrs(r, attrs)
    }

    pub(super) fn parse_expr_res_after_attrs(
        &mut self,
        r: Restrictions,
        attrs: AttrVec,
    ) -> PResult<Box<Expr>> {
        self.with_res(r, |p| p.parse_expr_assoc_after_attrs(MinPrec::Any, attrs))
    }

    fn parse_expr_assoc(&mut self, min_prec: MinPrec) -> PResult<Box<Expr>> {
        let attrs = self.parse_outer_attributes()?;
        self.parse_expr_assoc_after_attrs(min_prec, attrs)
    }

    fn parse_expr_assoc_after_attrs(
        &mut self,
        min_prec: MinPrec,
        attrs: AttrVec,
    ) -> PResult<Box<Expr>> {
        if self.token.is_range_separator() {
            return self.parse_expr_prefix_range(&attrs);
        }
        let lhs = self.parse_expr_prefix(attrs)?;
        self.parse_expr_assoc_rest_with(min_prec, lhs)
    }

    /// The operators after `lhs`, which is the start of a statement.
    pub(super) fn parse_stmt_assoc_rest(
        &mut self,
        restrictions: Restrictions,
        lhs: Box<Expr>,
    ) -> PResult<Box<Expr>> {
        self.with_res(restrictions, |p| {
            p.parse_expr_assoc_rest_with(MinPrec::Any, lhs)
        })
    }

    fn parse_expr_assoc_rest_with(
        &mut self,
        min_prec: MinPrec,
        mut lhs: Box<Expr>,
    ) -> PResult<Box<Expr>> {
        if self.expr_ends_stmt(&lhs) {
            return Ok(lhs);
        }
        while let Some(op) = AssocOp::from_token(&self.token) {
            let prec = op.precedence();
            if !min_prec.admits(prec) {
                break;
            }
            let op_span = self.token.span;
            let restrictions = if op.is_assign_like() {
                self.restrictions.and(Restrictions::NO_STRUCT_LITERAL)
            } else {
                self.restrictions
            };
            self.bump();
            if prec == ExprPrecedence::Compare
                && let ExprKind::Binary(lhs_op, ..) = &lhs.kind
                && lhs_op.node.precedence() == ExprPrecedence::Compare
            {
                return self.error_at("comparison operators cannot be chained", op_span);
            }
            let min_prec = if op.is_assign_like() {
                MinPrec::AtLeast(prec)
            } else {
                MinPrec::Above(prec)
            };
            let lo = lhs
                .attrs
                .iter()
                .find(|a| a.style == AttrStyle::Outer)
                .map_or(lhs.span, |a| a.span);
            let kind = match op {
                AssocOp::Cast => {
                    let ty = self.parse_ty_no_plus()?;
                    if matches!(
                        self.token.kind,
                        TokenKind::Question
                            | TokenKind::Dot
                            | TokenKind::OpenParen
                            | TokenKind::OpenBracket
                    ) {
                        return self.error("cast cannot be followed by a postfix operator");
                    }
                    ExprKind::Cast(lhs, ty)
                }
                AssocOp::Range(limits) => {
                    let rhs = if self.is_at_start_of_range_rhs() {
                        Some(self.parse_expr_assoc(min_prec)?)
                    } else if limits == RangeLimits::Closed {
                        return self.error_at("inclusive range with no end", op_span);
                    } else {
                        None
                    };
                    let hi = self.prev_token.span;
                    let kind = ExprKind::Range(Some(lhs), rhs, limits);
                    return Ok(self.mk_expr(lo.to(hi), kind));
                }
                _ => {
                    let rhs = self
                        .with_res(restrictions.without(Restrictions::STMT_EXPR), |p| {
                            p.parse_expr_assoc(min_prec)
                        })?;
                    let hi = rhs.span;
                    let kind = match op {
                        AssocOp::Binary(op) => ExprKind::Binary(respan(op_span, op), lhs, rhs),
                        AssocOp::AssignOp(op) => ExprKind::AssignOp(respan(op_span, op), lhs, rhs),
                        _ => ExprKind::Assign(lhs, rhs, op_span),
                    };
                    lhs = self.mk_expr(lo.to(hi), kind);
                    continue;
                }
            };
            lhs = self.mk_expr(lo.to(self.prev_token.span), kind);
        }
        Ok(lhs)
    }

    fn expr_ends_stmt(&self, expr: &Expr) -> bool {
        self.restrictions.contains(Restrictions::STMT_EXPR) && expr_is_complete(expr)
    }

    fn is_at_start_of_range_rhs(&self) -> bool {
        self.can_begin_expr()
            && !(self.check(TokenKind::OpenBrace)
                && self.restrictions.contains(Restrictions::NO_STRUCT_LITERAL))
    }

    fn parse_expr_prefix_range(&mut self, attrs: &[Attribute]) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let limits = match self.token.kind {
            TokenKind::DotDot => RangeLimits::HalfOpen,
            TokenKind::DotDotEq => RangeLimits::Closed,
            _ => return self.unexpected("expression"),
        };
        if !attrs.is_empty() {
            return self.error("attributes are not allowed on range expressions");
        }
        self.bump();
        let end = if self.is_at_start_of_range_rhs() {
            Some(self.parse_expr_assoc(MinPrec::Above(ExprPrecedence::Range))?)
        } else if limits == RangeLimits::Closed {
            return self.error_at("inclusive range with no end", lo);
        } else {
            None
        };
        let span = end.as_ref().map_or(lo, |e| lo.to(e.span));
        Ok(self.mk_expr(span, ExprKind::Range(None, end, limits)))
    }

    fn parse_expr_prefix(&mut self, attrs: AttrVec) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let op = match self.token.kind {
            TokenKind::Bang => Some(UnOp::Not),
            TokenKind::Minus => Some(UnOp::Neg),
            TokenKind::Star => Some(UnOp::Deref),
            TokenKind::And | TokenKind::AndAnd => None,
            _ => return self.parse_expr_dot_or_call(attrs),
        };
        let kind = if let Some(op) = op {
            self.bump();
            ExprKind::Unary(op, self.parse_expr_after_prefix()?)
        } else {
            self.break_and_eat(TokenKind::And);
            let (kind, mutbl) =
                if self.check_keyword(kw::Raw) && self.look_ahead(1, Token::is_mutability) {
                    self.bump();
                    let mutbl = self.parse_mutability();
                    if mutbl == Mutability::Not {
                        self.bump();
                    }
                    (BorrowKind::Raw, mutbl)
                } else {
                    match self.parse_pin_and_mut() {
                        (Pinnedness::Not, mutbl) => (BorrowKind::Ref, mutbl),
                        (Pinnedness::Pinned, mutbl) => (BorrowKind::Pin, mutbl),
                    }
                };
            ExprKind::AddrOf(kind, mutbl, self.parse_expr_after_prefix()?)
        };
        let hi = match &kind {
            ExprKind::Unary(_, e) | ExprKind::AddrOf(_, _, e) => e.span,
            _ => lo,
        };
        Ok(self.mk_expr_with_attrs(lo.to(hi), kind, attrs))
    }

    fn parse_expr_after_prefix(&mut self) -> PResult<Box<Expr>> {
        let attrs = self.parse_outer_attributes()?;
        if self.token.is_range_separator() {
            self.parse_expr_prefix_range(&attrs)
        } else {
            self.parse_expr_prefix(attrs)
        }
    }

    fn parse_expr_dot_or_call(&mut self, attrs: AttrVec) -> PResult<Box<Expr>> {
        let base = self.parse_expr_bottom()?;
        let lo = base.span;
        self.parse_expr_dot_or_call_with(attrs, base, lo)
    }

    /// The postfix operators after `expr`, the start of a statement.
    pub(super) fn parse_stmt_dot_or_call(
        &mut self,
        restrictions: Restrictions,
        attrs: AttrVec,
        expr: Box<Expr>,
        lo: Span,
    ) -> PResult<Box<Expr>> {
        self.with_res(restrictions, |p| {
            p.parse_expr_dot_or_call_with(attrs, expr, lo)
        })
    }

    fn parse_expr_dot_or_call_with(
        &mut self,
        mut attrs: AttrVec,
        mut expr: Box<Expr>,
        lo: Span,
    ) -> PResult<Box<Expr>> {
        loop {
            let kind = if self.eat(TokenKind::Question) {
                ExprKind::Try(expr)
            } else if self.eat(TokenKind::Dot) {
                expr = self.parse_dot_suffix_expr(lo, expr)?;
                continue;
            } else if self.expr_ends_stmt(&expr) {
                break;
            } else if self.check(TokenKind::OpenParen) {
                let args = self.parse_expr_paren_seq()?;
                ExprKind::Call(expr, args)
            } else if self.check(TokenKind::OpenBracket) {
                let open = self.token.span;
                self.bump();
                let index = self.parse_expr()?;
                self.expect(TokenKind::CloseBracket)?;
                ExprKind::Index(expr, index, open.to(self.prev_token.span))
            } else {
                break;
            };
            expr = self.mk_expr(lo.to(self.prev_token.span), kind);
        }
        if !attrs.is_empty() {
            attrs.append(&mut expr.attrs);
            expr.attrs = attrs;
        }
        Ok(expr)
    }

    fn parse_expr_paren_seq(&mut self) -> PResult<Vec<Box<Expr>>> {
        self.parse_paren_comma_seq(Self::parse_expr)
            .map(|(exprs, _)| exprs)
    }

    /// After the `.`.
    fn parse_dot_suffix_expr(&mut self, lo: Span, base: Box<Expr>) -> PResult<Box<Expr>> {
        let TokenKind::Literal(lit) = self.token.kind else {
            return self.parse_dot_suffix(base, lo);
        };
        let span = self.token.span;
        let text = lit.symbol.as_str();
        if lit.suffix.is_some() || !matches!(lit.kind, LitKind::Integer | LitKind::Float) {
            return self.unexpected("a field name");
        }
        let field = |base, name: &str, span: Span| {
            let ident = Ident::new(Symbol::intern(name), span);
            Box::new(Expr {
                kind: ExprKind::Field(base, ident),
                span: lo.to(span),
                attrs: AttrVec::new(),
            })
        };
        // `x.0.1` has a floating point number in it, `x.0.` as well.
        let Some((first, second)) = text.split_once('.') else {
            if text.contains(['+', '-']) {
                return self.unexpected("a field name");
            }
            self.bump();
            return Ok(field(base, text, span));
        };
        if text.contains(['+', '-']) {
            return self.unexpected("a field name");
        }
        let first_hi = span.lo() + BytePos::from_usize(first.len());
        let base = field(base, first, span.with_hi(first_hi));
        let dot = Span::new(first_hi, first_hi + BytePos(1));
        if second.is_empty() {
            self.prev_token = Token::new(
                TokenKind::Ident(Symbol::intern(first), false),
                span.with_hi(first_hi),
            );
            self.token = Token::new(TokenKind::Dot, dot);
            return Ok(base);
        }
        self.bump();
        Ok(field(base, second, span.with_lo(dot.hi())))
    }

    fn parse_dot_suffix(&mut self, base: Box<Expr>, lo: Span) -> PResult<Box<Expr>> {
        let name_span = self.token.span;
        let span = lo.to(name_span);
        if self.at_least_2018() && self.eat_keyword(kw::Await) {
            return Ok(self.mk_expr(span, ExprKind::Await(base, name_span)));
        }
        if self.eat_keyword(kw::Use) {
            return Ok(self.mk_expr(span, ExprKind::Use(base, name_span)));
        }
        if self.eat_keyword(kw::Match) {
            return self.parse_match_block(lo, base, MatchKind::Postfix);
        }
        if self.eat_keyword(kw::Yield) {
            return Ok(self.mk_expr(span, ExprKind::Yield(YieldKind::Postfix(base))));
        }
        let seg = self.parse_path_segment(PathStyle::Expr)?;
        if self.check(TokenKind::OpenParen) {
            let args = self.parse_expr_paren_seq()?;
            let hi = self.prev_token.span;
            let call = MethodCall {
                seg,
                receiver: base,
                args,
                span: name_span.to(hi),
            };
            return Ok(self.mk_expr(lo.to(hi), ExprKind::MethodCall(Box::new(call))));
        }
        if let Some(args) = &seg.args {
            return self.error_at(
                "field expressions cannot have generic arguments",
                args.span(),
            );
        }
        Ok(self.mk_expr(span, ExprKind::Field(base, seg.ident)))
    }

    fn parse_expr_bottom(&mut self) -> PResult<Box<Expr>> {
        let outer = self.restrictions;
        self.with_res(outer.without(Restrictions::ALLOW_LET), |p| {
            p.parse_expr_bottom_with(outer)
        })
    }

    fn parse_expr_bottom_with(&mut self, outer: Restrictions) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        match self.token.kind {
            TokenKind::Literal(_) => return self.parse_expr_lit(),
            TokenKind::OpenParen => {
                let (mut exprs, trailing) = self.parse_paren_comma_seq(|p| {
                    p.parse_expr_res(outer.and(Restrictions::ALLOW_LET))
                })?;
                let kind = if exprs.len() == 1 && !trailing {
                    ExprKind::Paren(exprs.remove(0))
                } else {
                    ExprKind::Tup(exprs)
                };
                return Ok(self.mk_expr(lo.to(self.prev_token.span), kind));
            }
            TokenKind::OpenBrace => {
                return self.parse_expr_block(None, lo, BlockCheckMode::Default);
            }
            TokenKind::Or | TokenKind::OrOr => return self.parse_expr_closure(),
            TokenKind::OpenBracket => return self.parse_expr_array_or_repeat(),
            TokenKind::Lifetime(..) => return self.parse_expr_labeled(),
            _ => {}
        }
        if let Some(args) = self.eat_builtin_syntax()? {
            let span = lo.to(self.prev_token.span);
            return Ok(self.mk_expr(span, ExprKind::Builtin(args)));
        }
        if self.check_path() {
            return self.parse_expr_path_start();
        }
        match self.token.non_raw_name() {
            Some(name) => self.parse_expr_keyword(name, lo, outer),
            None => self.unexpected("expression"),
        }
    }

    fn parse_expr_keyword(
        &mut self,
        name: Symbol,
        lo: Span,
        outer: Restrictions,
    ) -> PResult<Box<Expr>> {
        let kind = match name {
            kw::Move if self.look_ahead(1, |t| t.kind == TokenKind::OpenParen) => {
                self.bump();
                self.expect(TokenKind::OpenParen)?;
                let value = self.parse_expr()?;
                self.expect(TokenKind::CloseParen)?;
                ExprKind::Move(value, lo)
            }
            kw::Move | kw::Use | kw::Static => return self.parse_expr_closure(),
            kw::Const if self.check_const_closure() => return self.parse_expr_closure(),
            kw::Const if self.check_inline_const(0) => return self.parse_const_block(),
            kw::For if self.choose_generics_over_qpath(1) => return self.parse_expr_closure(),
            kw::If => {
                self.bump();
                return self.parse_expr_if(lo);
            }
            kw::For | kw::While | kw::Loop => return self.parse_expr_loop(None, lo),
            kw::Match => {
                self.bump();
                let scrutinee = self.parse_expr_res(Restrictions::NO_STRUCT_LITERAL)?;
                return self.parse_match_block(lo, scrutinee, MatchKind::Prefix);
            }
            kw::Unsafe => {
                self.bump();
                let rules = BlockCheckMode::Unsafe(UnsafeSource::UserProvided);
                return self.parse_expr_block(None, lo, rules);
            }
            kw::Try if self.at_least_2018() => {
                self.bump();
                let ty = if self.eat_keyword(kw::Bikeshed) {
                    Some(self.parse_ty()?)
                } else {
                    None
                };
                let (attrs, body) = self.parse_inner_attrs_and_block()?;
                let span = lo.to(body.span);
                return Ok(self.mk_expr_with_attrs(span, ExprKind::TryBlock(body, ty), attrs));
            }
            kw::Return => {
                self.bump();
                ExprKind::Ret(self.parse_expr_opt()?)
            }
            kw::Continue => {
                self.bump();
                let label = self.eat_lifetime().map(|l| Label { ident: l.ident });
                ExprKind::Continue(label)
            }
            kw::Break => {
                self.bump();
                let label = self.eat_lifetime().map(|l| Label { ident: l.ident });
                if label.is_some() && self.check(TokenKind::Colon) {
                    return self.error("a labeled loop needs parentheses here");
                }
                let value = if self.check(TokenKind::OpenBrace)
                    && self.restrictions.contains(Restrictions::NO_STRUCT_LITERAL)
                {
                    None
                } else {
                    self.parse_expr_opt()?
                };
                ExprKind::Break(label, value)
            }
            kw::Yield => {
                self.bump();
                ExprKind::Yield(YieldKind::Prefix(self.parse_expr_opt()?))
            }
            kw::Do if self.is_keyword_ahead(1, &[kw::Yeet]) => {
                self.bump();
                self.bump();
                ExprKind::Yeet(self.parse_expr_opt()?)
            }
            kw::Become => {
                self.bump();
                ExprKind::Become(self.parse_expr()?)
            }
            kw::Let => return self.parse_expr_let(lo, outer),
            kw::Underscore => {
                self.bump();
                ExprKind::Underscore
            }
            kw::Gen if self.is_gen_block(kw::Gen, 0) => return self.parse_gen_block(),
            kw::Async if self.at_least_2018() => {
                let is_block = self.is_gen_block(kw::Async, 0)
                    || self.edition() >= Edition::Edition2024 && self.is_gen_block(kw::Gen, 1);
                return if is_block {
                    self.parse_gen_block()
                } else {
                    self.parse_expr_closure()
                };
            }
            kw::True | kw::False => return self.parse_expr_lit(),
            _ => return self.unexpected("expression"),
        };
        Ok(self.mk_expr(lo.to(self.prev_token.span), kind))
    }

    fn parse_expr_opt(&mut self) -> PResult<Option<Box<Expr>>> {
        if self.can_begin_expr() {
            self.parse_expr().map(Some)
        } else {
            Ok(None)
        }
    }

    pub(super) fn parse_token_lit(&mut self) -> PResult<Lit> {
        let lit = match self.token.kind {
            TokenKind::Literal(lit) => lit,
            TokenKind::Ident(name, false) if name.is_bool_lit() => Lit {
                kind: LitKind::Bool,
                symbol: name,
                suffix: None,
            },
            _ => return self.unexpected("expression"),
        };
        self.bump();
        Ok(lit)
    }

    fn parse_expr_lit(&mut self) -> PResult<Box<Expr>> {
        let lit = self.parse_token_lit()?;
        Ok(self.mk_expr(self.prev_token.span, ExprKind::Lit(lit)))
    }

    pub(super) fn parse_literal_maybe_minus(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let minus = self.eat(TokenKind::Minus);
        let expr = self.parse_expr_lit()?;
        if minus {
            let span = lo.to(expr.span);
            Ok(self.mk_expr(span, ExprKind::Unary(UnOp::Neg, expr)))
        } else {
            Ok(expr)
        }
    }

    fn parse_expr_array_or_repeat(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        self.bump();
        let mut exprs = Vec::new();
        let mut trailing = true;
        while !self.eat(TokenKind::CloseBracket) {
            if !trailing {
                return self.unexpected("`,` or `]`");
            }
            exprs.push(self.parse_expr()?);
            if exprs.len() == 1 && self.eat(TokenKind::Semi) {
                let count = self.parse_expr_anon_const()?;
                self.expect(TokenKind::CloseBracket)?;
                let kind = ExprKind::Repeat(exprs.remove(0), count);
                return Ok(self.mk_expr(lo.to(self.prev_token.span), kind));
            }
            trailing = self.eat(TokenKind::Comma);
        }
        Ok(self.mk_expr(lo.to(self.prev_token.span), ExprKind::Array(exprs)))
    }

    fn parse_expr_path_start(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let (qself, path) = self.parse_maybe_qpath(PathStyle::Expr)?;
        if self.check(TokenKind::Bang) {
            if qself.is_some() {
                return self.error("macros cannot use qualified paths");
            }
            self.bump();
            let args = self.parse_delim_args()?;
            let kind = ExprKind::MacCall(Box::new(MacCall { path, args }));
            return Ok(self.mk_expr(lo.to(self.prev_token.span), kind));
        }
        if self.check(TokenKind::OpenBrace)
            && !self.restrictions.contains(Restrictions::NO_STRUCT_LITERAL)
        {
            return self.parse_expr_struct(qself, path);
        }
        Ok(self.mk_expr(path.span, ExprKind::Path(qself, path)))
    }

    /// At the `{`.
    pub(super) fn parse_expr_struct(
        &mut self,
        qself: Option<Box<QSelf>>,
        path: Path,
    ) -> PResult<Box<Expr>> {
        let lo = path.span;
        self.expect(TokenKind::OpenBrace)?;
        let mut fields = Vec::new();
        let mut rest = StructRest::None;
        while !self.check(TokenKind::CloseBrace) {
            if self.eat(TokenKind::DotDot) {
                rest = if self.check(TokenKind::CloseBrace) {
                    StructRest::Rest(self.prev_token.span)
                } else {
                    StructRest::Base(self.parse_expr()?)
                };
                break;
            }
            fields.push(self.parse_expr_field()?);
            if !self.eat(TokenKind::Comma) && !self.check(TokenKind::CloseBrace) {
                return self.unexpected("`,` or `}`");
            }
        }
        self.expect(TokenKind::CloseBrace)?;
        let kind = ExprKind::Struct(Box::new(StructExpr {
            qself,
            path,
            fields,
            rest,
        }));
        Ok(self.mk_expr(lo.to(self.prev_token.span), kind))
    }

    fn parse_expr_field(&mut self) -> PResult<ExprField> {
        let attrs = self.parse_outer_attributes()?;
        let lo = self.token.span;
        if !self.look_ahead(1, |t| *t == TokenKind::Colon) {
            let ident = self.parse_ident()?;
            let expr = self.mk_expr(lo, ExprKind::Path(None, Path::from_ident(ident)));
            return Ok(ExprField {
                attrs,
                span: lo,
                ident,
                expr,
                is_shorthand: true,
            });
        }
        let ident = self.parse_field_name()?;
        self.bump();
        let expr = self.parse_expr()?;
        Ok(ExprField {
            attrs,
            span: lo.to(expr.span),
            ident,
            expr,
            is_shorthand: false,
        })
    }

    fn parse_expr_labeled(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let label = self.eat_lifetime().map(|l| Label { ident: l.ident });
        self.expect(TokenKind::Colon)?;
        if self.check(TokenKind::OpenBrace) {
            self.parse_expr_block(label, lo, BlockCheckMode::Default)
        } else {
            self.parse_expr_loop(label, lo)
        }
    }

    fn parse_expr_loop(&mut self, label: Option<Label>, lo: Span) -> PResult<Box<Expr>> {
        let (kind, attrs) = if self.eat_keyword(kw::Loop) {
            let loop_span = self.prev_token.span;
            let (attrs, body) = self.parse_inner_attrs_and_block()?;
            let span = lo.to(loop_span);
            (ExprKind::Loop(body, label, span), attrs)
        } else if self.eat_keyword(kw::While) {
            let cond = self.parse_expr_cond()?;
            let (attrs, body) = self.parse_inner_attrs_and_block()?;
            (ExprKind::While(cond, body, label), attrs)
        } else if self.eat_keyword(kw::For) {
            let kind = if self.at_least_2018() && self.eat_keyword(kw::Await) {
                ForLoopKind::ForAwait
            } else {
                ForLoopKind::For
            };
            let pat = Box::new(self.parse_pat_allow_top_guard()?);
            self.expect_keyword(kw::In)?;
            let iter = self.parse_expr_res(Restrictions::NO_STRUCT_LITERAL)?;
            let (attrs, body) = self.parse_inner_attrs_and_block()?;
            let for_loop = ForLoop {
                pat,
                iter,
                body,
                label,
                kind,
            };
            (ExprKind::ForLoop(Box::new(for_loop)), attrs)
        } else {
            return self.unexpected("`while`, `for`, `loop` or `{` after a label");
        };
        if self.check_keyword(kw::Else) {
            return self.error("loops do not support `else`");
        }
        Ok(self.mk_expr_with_attrs(lo.to(self.prev_token.span), kind, attrs))
    }

    pub(super) fn parse_expr_block(
        &mut self,
        label: Option<Label>,
        lo: Span,
        rules: BlockCheckMode,
    ) -> PResult<Box<Expr>> {
        let (attrs, block) = self.parse_block_common(lo, rules)?;
        let span = lo.to(block.span);
        Ok(self.mk_expr_with_attrs(span, ExprKind::Block(block, label), attrs))
    }

    /// `const { .. }`
    pub(super) fn parse_const_block(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        self.expect_keyword(kw::Const)?;
        let (attrs, block) = self.parse_inner_attrs_and_block()?;
        let span = lo.to(block.span);
        let value = self.mk_expr(block.span, ExprKind::Block(block, None));
        let kind = ExprKind::ConstBlock(AnonConst { value });
        Ok(self.mk_expr_with_attrs(span, kind, attrs))
    }

    fn is_gen_block(&self, kw: Symbol, n: usize) -> bool {
        let n = n + 1;
        self.is_keyword_ahead(n - 1, &[kw])
            && (self.look_ahead(n, |t| *t == TokenKind::OpenBrace)
                || self.is_keyword_ahead(n, &[kw::Move, kw::Use])
                    && self.look_ahead(n + 1, |t| *t == TokenKind::OpenBrace))
    }

    /// `async gen {`
    pub(super) fn is_async_gen_block(&self) -> bool {
        self.check_keyword(kw::Async) && self.is_gen_block(kw::Gen, 1)
    }

    fn parse_gen_block(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let kind = if !self.eat_keyword(kw::Async) {
            self.expect_keyword(kw::Gen)?;
            CoroutineKind::Gen
        } else if self.eat_keyword(kw::Gen) {
            CoroutineKind::AsyncGen
        } else {
            CoroutineKind::Async
        };
        let capture = self.parse_capture_clause();
        let decl_span = lo.to(self.prev_token.span);
        let (attrs, body) = self.parse_inner_attrs_and_block()?;
        let span = lo.to(self.prev_token.span);
        let kind = ExprKind::Gen(capture, body, kind, decl_span);
        Ok(self.mk_expr_with_attrs(span, kind, attrs))
    }

    fn parse_capture_clause(&mut self) -> CaptureBy {
        if self.eat_keyword(kw::Move) {
            CaptureBy::Value {
                move_kw: self.prev_token.span,
            }
        } else if self.eat_keyword(kw::Use) {
            CaptureBy::Use {
                use_kw: self.prev_token.span,
            }
        } else {
            CaptureBy::Ref
        }
    }

    fn parse_expr_closure(&mut self) -> PResult<Box<Expr>> {
        let lo = self.token.span;
        let (generic_params, has_binder) = self.parse_higher_ranked_binder()?;
        let binder = if has_binder {
            ClosureBinder::For {
                span: lo.to(self.prev_token.span),
                generic_params,
            }
        } else {
            ClosureBinder::NotPresent
        };
        let constness = self.parse_const_closure_or_item(true);
        let movability = if self.eat_keyword(kw::Static) {
            Movability::Static
        } else {
            Movability::Movable
        };
        let coroutine_marker = self.parse_coroutine_marker();
        let capture_clause = self.parse_capture_clause();
        let arg_lo = self.token.span;
        let inputs = if self.eat(TokenKind::OrOr) {
            Vec::new()
        } else {
            self.expect(TokenKind::Or)?;
            let mut inputs = Vec::new();
            while !self.break_and_eat(TokenKind::Or) {
                inputs.push(self.parse_closure_param()?);
                if !self.eat(TokenKind::Comma) {
                    self.expect_broken(TokenKind::Or)?;
                    break;
                }
            }
            inputs
        };
        let fn_arg_span = arg_lo.to(self.prev_token.span);
        let output = self.parse_ret_ty(true)?;
        let fn_decl_span = lo.to(self.prev_token.span);
        let body = match &output {
            FnRetTy::Default(_) => {
                let r = self
                    .restrictions
                    .without(Restrictions::STMT_EXPR.or(Restrictions::ALLOW_LET));
                self.parse_expr_res(r)?
            }
            FnRetTy::Ty(_) => {
                self.parse_expr_block(None, self.token.span, BlockCheckMode::Default)?
            }
        };
        let span = lo.to(body.span);
        let closure = Closure {
            binder,
            capture_clause,
            constness,
            coroutine_marker,
            movability,
            fn_decl: Box::new(FnDecl { inputs, output }),
            body,
            fn_decl_span,
            fn_arg_span,
        };
        Ok(self.mk_expr(span, ExprKind::Closure(Box::new(closure))))
    }

    fn parse_closure_param(&mut self) -> PResult<Param> {
        let lo = self.token.span;
        let attrs = self.parse_outer_attributes()?;
        let pat = Box::new(self.parse_pat_no_top_alt()?);
        let ty = if self.eat(TokenKind::Colon) {
            self.parse_ty()?
        } else {
            self.mk_ty(pat.span, TyKind::Infer)
        };
        Ok(Param {
            attrs,
            ty,
            pat,
            span: lo.to(self.prev_token.span),
        })
    }

    /// The condition of an `if` or a `while`.
    fn parse_expr_cond(&mut self) -> PResult<Box<Expr>> {
        let restrictions = Restrictions::NO_STRUCT_LITERAL.or(Restrictions::ALLOW_LET);
        let cond = self.parse_expr_res(restrictions)?;
        self.check_let_chain(&cond, self.edition() >= Edition::Edition2024)?;
        Ok(cond)
    }

    /// `let` may only be an operand of `&&` at the top.
    fn check_let_chain(&self, cond: &Expr, chains_allowed: bool) -> PResult<()> {
        match &cond.kind {
            ExprKind::Let(..) => Ok(()),
            ExprKind::Binary(op, lhs, rhs) if op.node == BinOpKind::And => {
                if !chains_allowed && (contains_let(lhs) || contains_let(rhs)) {
                    let message = "let chains are only allowed in Rust 2024 or later";
                    return self.error_at(message, cond.span);
                }
                self.check_let_chain(lhs, chains_allowed)?;
                self.check_let_chain(rhs, chains_allowed)
            }
            _ if contains_let(cond) => {
                self.error_at("`let` is not supported in this position", cond.span)
            }
            _ => Ok(()),
        }
    }

    /// After the `if`.
    fn parse_expr_if(&mut self, lo: Span) -> PResult<Box<Expr>> {
        let cond = self.parse_expr_cond()?;
        let then = self.parse_block()?;
        let els = if self.eat_keyword(kw::Else) {
            let else_lo = self.token.span;
            Some(if self.eat_keyword(kw::If) {
                self.parse_expr_if(else_lo)?
            } else {
                let block = self.parse_block()?;
                self.mk_expr(block.span, ExprKind::Block(block, None))
            })
        } else {
            None
        };
        let span = lo.to(self.prev_token.span);
        Ok(self.mk_expr(span, ExprKind::If(cond, then, els)))
    }

    fn parse_expr_let(&mut self, lo: Span, outer: Restrictions) -> PResult<Box<Expr>> {
        if !outer.contains(Restrictions::ALLOW_LET) {
            return self.error("expected expression, found `let` statement");
        }
        self.bump();
        let pat = Box::new(self.parse_pat_no_top_guard()?);
        self.expect(TokenKind::Eq)?;
        let expr = self.parse_expr_assoc(MinPrec::Above(ExprPrecedence::LAnd))?;
        let span = lo.to(expr.span);
        Ok(self.mk_expr(span, ExprKind::Let(pat, expr, span)))
    }

    fn parse_match_block(
        &mut self,
        lo: Span,
        scrutinee: Box<Expr>,
        kind: MatchKind,
    ) -> PResult<Box<Expr>> {
        self.expect(TokenKind::OpenBrace)?;
        let attrs = self.parse_inner_attributes()?;
        let mut arms = Vec::new();
        while !self.eat(TokenKind::CloseBrace) {
            arms.push(self.parse_arm()?);
        }
        let span = lo.to(self.prev_token.span);
        Ok(self.mk_expr_with_attrs(span, ExprKind::Match(scrutinee, arms, kind), attrs))
    }

    fn parse_arm(&mut self) -> PResult<Arm> {
        let attrs = self.parse_outer_attributes()?;
        let lo = self.token.span;
        let pat = Box::new(self.parse_pat_no_top_guard()?);
        let guard = if self.eat_keyword(kw::If) {
            let if_span = self.prev_token.span;
            let cond = *self.parse_expr_res(Restrictions::ALLOW_LET)?;
            self.check_let_chain(&cond, true)?;
            Some(Box::new(Guard {
                span_with_leading_if: if_span.to(cond.span),
                cond,
            }))
        } else {
            None
        };
        if !self.check(TokenKind::FatArrow) && pat.could_be_never_pattern() {
            let span = lo.to(self.prev_token.span);
            self.end_arm()?;
            return Ok(Arm {
                attrs,
                pat,
                guard,
                body: None,
                span,
            });
        }
        self.expect(TokenKind::FatArrow)?;
        let body = self.parse_expr_res(Restrictions::STMT_EXPR)?;
        let span = lo.to(body.span);
        if expr_is_complete(&body) {
            self.eat(TokenKind::Comma);
        } else {
            self.end_arm()?;
        }
        Ok(Arm {
            attrs,
            pat,
            guard,
            body: Some(body),
            span,
        })
    }

    fn end_arm(&mut self) -> PResult<()> {
        if self.eat(TokenKind::Comma) || self.check(TokenKind::CloseBrace) {
            Ok(())
        } else {
            self.unexpected("`,` or `}` after a match arm")
        }
    }
}

/// Whether there is a `let` in one of the places where the parser takes it to check it later.
fn contains_let(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Let(..) => true,
        ExprKind::Binary(_, a, b) | ExprKind::Assign(a, b, _) | ExprKind::AssignOp(_, a, b) => {
            contains_let(a) || contains_let(b)
        }
        ExprKind::Unary(_, e)
        | ExprKind::AddrOf(_, _, e)
        | ExprKind::Paren(e)
        | ExprKind::Cast(e, _)
        | ExprKind::Try(e)
        | ExprKind::Field(e, _)
        | ExprKind::Await(e, _) => contains_let(e),
        ExprKind::Range(a, b, _) => {
            a.as_deref().is_some_and(contains_let) || b.as_deref().is_some_and(contains_let)
        }
        ExprKind::Tup(exprs) => exprs.iter().any(|e| contains_let(e)),
        ExprKind::MethodCall(call) => contains_let(&call.receiver),
        _ => false,
    }
}
