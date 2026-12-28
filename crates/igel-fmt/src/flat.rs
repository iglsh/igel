//! Finds expressions, types and patterns on one line that their layout would not change, without
//! laying them out: most code is formatted already, and what is short stays on its line.
//!
//! This has to know how everything it accepts is laid out, so it accepts only what is simple. The
//! debug build lays out all of it nevertheless and compares.

use crate::config::{
    Config, FloatLiteralTrailingZero, HexLiteralCase, IndentStyle, SeparatorPlace,
    SeparatorTactic, StyleEdition, TypeDensity,
};
use crate::rewrite::{RewriteContext, RewriteResult};
use crate::shape::Shape;
use crate::syntax::ast::{
    self, AngleBracketedArg, BindingMode, ByRef, CaptureBy, ClosureBinder, Expr, ExprKind, FnRetTy,
    GenericArg, GenericArgs, LocalKind, Movability, Mutability, Pat, PatKind, Path, StructRest, Ty,
    TyKind,
};
use crate::syntax::span::{BytePos, Span};
use crate::syntax::symbol::kw;
use crate::syntax::token::LitKind;

/// The text of `expr` if the layout is the same in this shape.
pub(crate) fn unchanged_expr(
    expr: &Expr,
    context: &RewriteContext<'_>,
    shape: Shape,
) -> Option<String> {
    // Statements without a semicolon get one.
    let is_jump = matches!(
        expr.kind,
        ExprKind::Ret(_) | ExprKind::Break(..) | ExprKind::Continue(_)
    );
    let shape = shape.sub_width_opt(usize::from(is_jump))?;
    unchanged(expr.span, context, shape, |line| line.expr(expr))
}

pub(crate) fn unchanged_type(
    ty: &Ty,
    context: &RewriteContext<'_>,
    shape: Shape,
) -> Option<String> {
    unchanged(ty.span, context, shape, |line| line.ty(ty))
}

pub(crate) fn unchanged_pattern(
    pat: &Pat,
    context: &RewriteContext<'_>,
    shape: Shape,
) -> Option<String> {
    unchanged(pat.span, context, shape, |line| line.pat(pat))
}

pub(crate) fn unchanged_let(
    local: &ast::Local,
    context: &RewriteContext<'_>,
    shape: Shape,
) -> Option<String> {
    unchanged(local.span, context, shape, |line| line.local(local))
}

fn unchanged(
    span: Span,
    context: &RewriteContext<'_>,
    shape: Shape,
    nesting: impl FnOnce(&Line<'_>) -> Option<Nesting>,
) -> Option<String> {
    let len = (span.hi().0 - span.lo().0) as usize;
    // The left side of a pair gets what the line has left, whatever the width of the shape.
    let width = shape.width.min(context.budget(shape.used_width()));
    if len > width || len == 0 || !has_simple_style(context.config) || check::is_running() {
        return None;
    }
    let text = context.snippet(span);
    let line = Line {
        source: context.snippet_provider.entire_snippet().as_bytes(),
        config: context.config,
    };
    if !text.bytes().all(|b| matches!(b, b' '..=b'~')) {
        return None;
    }
    // What is in a list is also laid out for the case that the list needs several lines.
    let slack = nesting(&line)?.0 * (context.config.tab_spaces() + 1);
    (len + slack <= width).then(|| text.to_owned())
}

/// Without the options that change more than widths.
fn has_simple_style(config: &Config) -> bool {
    config.indent_style() == IndentStyle::Block
        && !config.format_strings()
        && config.hex_literal_case() == HexLiteralCase::Preserve
        && config.float_literal_trailing_zero() == FloatLiteralTrailingZero::Preserve
        && config.struct_lit_single_line()
        && config.type_punctuation_density() == TypeDensity::Wide
        && !config.space_before_colon()
        && config.space_after_colon()
        && !config.spaces_around_ranges()
        && config.binop_separator() == SeparatorPlace::Front
        && !config.overflow_delimited_expr()
        && config.struct_field_align_threshold() == 0
        && !config.force_multiline_blocks()
        && config.trailing_comma() == SeparatorTactic::Vertical
        && !config.condense_wildcard_suffixes()
        && !config.use_try_shorthand()
}

/// How many lists are in one another.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Nesting(usize);

const NOT_NESTED: Nesting = Nesting(0);

impl Nesting {
    fn deeper(self) -> Nesting {
        Nesting(self.0 + 1)
    }
}

struct Line<'a> {
    source: &'a [u8],
    config: &'a Config,
}

impl Line<'_> {
    fn text(&self, lo: BytePos, hi: BytePos) -> &[u8] {
        self.source
            .get(lo.to_usize()..hi.to_usize())
            .unwrap_or_default()
    }

    fn is(&self, lo: BytePos, hi: BytePos, text: &str) -> Option<()> {
        (lo <= hi && self.text(lo, hi) == text.as_bytes()).then_some(())
    }

    /// `items` from `lo` to `hi`, separated by nothing but `, `.
    fn list<'i, T: 'i>(
        &self,
        items: impl IntoIterator<Item = &'i T>,
        lo: BytePos,
        hi: BytePos,
        item: impl Fn(&T) -> Option<(Span, Nesting)>,
    ) -> Option<Nesting> {
        let mut end = lo;
        let mut nesting = NOT_NESTED;
        for (i, element) in items.into_iter().enumerate() {
            let (span, inner) = item(element)?;
            self.is(end, span.lo(), if i == 0 { "" } else { ", " })?;
            end = span.hi();
            nesting = nesting.max(inner);
        }
        (end == hi).then_some(nesting.deeper())
    }

    fn exprs(&self, exprs: &[Box<Expr>], lo: BytePos, hi: BytePos) -> Option<Nesting> {
        self.list(exprs, lo, hi, |expr| Some((expr.span, self.expr(expr)?)))
    }

    /// The arguments with their parentheses.
    fn args(&self, args: &[Box<Expr>], lo: BytePos, hi: BytePos) -> Option<Nesting> {
        let (start, end) = (lo + BytePos(1), hi - BytePos(1));
        self.is(lo, start, "(")?;
        let is_limited = !matches!(
            args,
            [arg] if matches!(arg.kind, ExprKind::Lit(_) | ExprKind::Path(..))
        );
        if is_limited && (end - start).to_usize() > self.config.fn_call_width() {
            return None;
        }
        self.exprs(args, start, end)
    }

    fn expr(&self, expr: &Expr) -> Option<Nesting> {
        let (lo, hi) = (expr.span.lo(), expr.span.hi());
        if !expr.attrs.is_empty() {
            return None;
        }
        let prefixed = |prefix: &str, inner: &Expr| {
            self.is(lo, inner.span.lo(), prefix)?;
            self.expr(inner)
        };
        match &expr.kind {
            ExprKind::Lit(_) | ExprKind::Underscore => Some(NOT_NESTED),
            ExprKind::Path(None, path) => self.path(path, true),
            ExprKind::Paren(inner) => {
                if matches!(inner.kind, ExprKind::Paren(_)) {
                    return None;
                }
                self.is(inner.span.hi(), hi, ")")?;
                prefixed("(", inner)
            }
            ExprKind::Unary(op, inner) => prefixed(op.as_str(), inner),
            ExprKind::AddrOf(ast::BorrowKind::Ref, mutability, inner) => {
                prefixed(borrow(*mutability), inner)
            }
            ExprKind::Try(_)
            | ExprKind::Field(..)
            | ExprKind::Await(..)
            | ExprKind::MethodCall(_) => self.chain(expr),
            ExprKind::Call(callee, args) => {
                let nesting = self.expr(callee)?;
                Some(nesting.max(self.args(args, callee.span.hi(), hi)?))
            }
            ExprKind::Binary(op, left, right) => {
                let is_let = |expr: &Expr| matches!(expr.kind, ExprKind::Let(..));
                if is_let(left) || is_let(right) {
                    return None;
                }
                self.is(left.span.hi(), op.span.lo(), " ")?;
                self.is(op.span.hi(), right.span.lo(), " ")?;
                Some(self.expr(left)?.max(self.expr(right)?))
            }
            ExprKind::Cast(inner, ty) => {
                self.is(inner.span.hi(), ty.span.lo(), " as ")?;
                Some(self.expr(inner)?.max(self.ty(ty)?))
            }
            ExprKind::Index(base, index, _) => {
                self.is(base.span.hi(), index.span.lo(), "[")?;
                self.is(index.span.hi(), hi, "]")?;
                Some(self.expr(base)?.max(self.expr(index)?))
            }
            ExprKind::Tup(items) if items.len() != 1 => self.args(items, lo, hi),
            ExprKind::Array(items) => {
                let (start, end) = (lo + BytePos(1), hi - BytePos(1));
                self.is(lo, start, "[")?;
                if (end - start).to_usize() > self.config.array_width() {
                    return None;
                }
                self.exprs(items, start, end)
            }
            ExprKind::Repeat(value, count) => {
                self.is(value.span.hi(), count.value.span.lo(), "; ")?;
                self.is(count.value.span.hi(), hi, "]")?;
                Some(prefixed("[", value)?.max(self.expr(&count.value)?))
            }
            ExprKind::Range(Some(left), Some(right), limits) => {
                self.is(left.span.hi(), right.span.lo(), limits.as_str())?;
                if self.text(left.span.lo(), left.span.hi()).ends_with(b".") {
                    return None;
                }
                Some(self.expr(left)?.max(self.expr(right)?))
            }
            ExprKind::Struct(literal) => self.struct_literal(literal, expr.span),
            ExprKind::Ret(None) => Some(NOT_NESTED),
            ExprKind::Ret(Some(inner)) => prefixed("return ", inner),
            ExprKind::Continue(None) | ExprKind::Break(None, None) => Some(NOT_NESTED),
            ExprKind::Assign(left, right, _) => {
                self.is(left.span.hi(), right.span.lo(), " = ")?;
                Some(self.expr(left)?.max(self.expr(right)?))
            }
            ExprKind::AssignOp(op, left, right) => {
                self.is(left.span.hi(), op.span.lo(), " ")?;
                self.is(op.span.hi(), right.span.lo(), " ")?;
                Some(self.expr(left)?.max(self.expr(right)?))
            }
            ExprKind::Let(pat, value, _) => {
                self.is(lo, pat.span.lo(), "let ")?;
                self.is(pat.span.hi(), value.span.lo(), " = ")?;
                Some(self.pat(pat)?.max(self.expr(value)?))
            }
            ExprKind::Closure(closure) => self.closure(closure, expr.span),
            _ => None,
        }
    }

    /// Fields, method calls and the like on one another.
    fn chain(&self, expr: &Expr) -> Option<Nesting> {
        let mut nesting = NOT_NESTED;
        let mut links = 0;
        let mut last_tries = 0;
        let mut root = expr;
        loop {
            let hi = root.span.hi();
            let receiver = match &root.kind {
                ExprKind::Try(receiver) => {
                    self.is(receiver.span.hi(), hi, "?")?;
                    if links == 0 {
                        last_tries += 1;
                    }
                    receiver
                }
                ExprKind::Field(receiver, field) => {
                    self.is(receiver.span.hi(), field.span.lo(), ".")?;
                    let is_index = |name: &str| name.bytes().all(|b| b.is_ascii_digit());
                    let is_nested = is_index(field.as_str())
                        && matches!(&receiver.kind, ExprKind::Field(_, f) if is_index(f.as_str()));
                    // `x.0 .1`
                    if is_nested && self.config.style_edition() <= StyleEdition::Edition2021 {
                        return None;
                    }
                    links += 1;
                    receiver
                }
                ExprKind::Await(receiver, _) => {
                    self.is(receiver.span.hi(), hi, ".await")?;
                    links += 1;
                    receiver
                }
                ExprKind::MethodCall(call) => {
                    let name = call.seg.ident.span;
                    self.is(call.receiver.span.hi(), name.lo(), ".")?;
                    let end = match call.seg.args.as_deref() {
                        Some(args) => {
                            nesting = nesting.max(self.generic_args(args, name.hi(), true)?);
                            args.span().hi()
                        }
                        None => name.hi(),
                    };
                    nesting = nesting.max(self.args(&call.args, end, hi)?);
                    links += 1;
                    &call.receiver
                }
                _ => break,
            };
            if !receiver.attrs.is_empty() {
                return None;
            }
            root = receiver;
        }
        if links > 0 {
            let len = (expr.span.hi().0 - expr.span.lo().0) as usize;
            let is_too_wide = links > 1 && len + last_tries > self.config.chain_width();
            // `1. .method()`
            let ends_in_dot = self.text(root.span.lo(), root.span.hi()).ends_with(b".");
            if is_too_wide || ends_in_dot || matches!(root.kind, ExprKind::Closure(_)) {
                return None;
            }
            nesting = nesting.deeper();
        }
        Some(nesting.max(self.expr(root)?))
    }

    fn struct_literal(&self, literal: &ast::StructExpr, span: Span) -> Option<Nesting> {
        if literal.qself.is_some() || !matches!(literal.rest, StructRest::None) {
            return None;
        }
        let path = &literal.path;
        let path_nesting = self.path(path, true)?;
        let (Some(first), Some(last)) = (literal.fields.first(), literal.fields.last()) else {
            self.is(path.span.hi(), span.hi(), " {}")?;
            return Some(path_nesting.deeper());
        };
        let (start, end) = (first.span.lo(), last.span.hi());
        if (end - start).to_usize() > self.config.struct_lit_width() {
            return None;
        }
        self.is(path.span.hi(), start, " { ")?;
        self.is(end, span.hi(), " }")?;
        let fields = self.list(&literal.fields, start, end, |field| {
            if !field.attrs.is_empty() {
                return None;
            }
            if field.is_shorthand {
                return Some((field.span, NOT_NESTED));
            }
            let (name, value) = (field.ident.span, field.expr.span);
            let could_be_shorter = self.config.use_field_init_shorthand()
                && self.text(name.lo(), name.hi()) == self.text(value.lo(), value.hi());
            if could_be_shorter {
                return None;
            }
            self.is(name.hi(), value.lo(), ": ")?;
            Some((field.span, self.expr(&field.expr)?))
        })?;
        Some(fields.max(path_nesting))
    }

    fn closure(&self, closure: &ast::Closure, span: Span) -> Option<Nesting> {
        let is_plain = matches!(closure.binder, ClosureBinder::NotPresent)
            && closure.constness == ast::Const::No
            && closure.coroutine_marker.is_none()
            && closure.movability == Movability::Movable
            && matches!(closure.fn_decl.output, FnRetTy::Default(_));
        if !is_plain {
            return None;
        }
        let start = match closure.capture_clause {
            CaptureBy::Ref => span.lo(),
            CaptureBy::Value { .. } => {
                self.is(span.lo(), span.lo() + BytePos(5), "move ")?;
                span.lo() + BytePos(5)
            }
            CaptureBy::Use { .. } => return None,
        };
        let params_start = start + BytePos(1);
        self.is(start, params_start, "|")?;
        let body = &closure.body;
        // 2 = "| "
        let params_end = BytePos(body.span.lo().0.checked_sub(2)?);
        self.is(params_end, body.span.lo(), "| ")?;
        let params = self.list(&closure.fn_decl.inputs, params_start, params_end, |param| {
            if !param.attrs.is_empty() {
                return None;
            }
            let nesting = self.pat(&param.pat)?;
            let (pat, ty) = (param.pat.span, param.ty.span);
            if matches!(param.ty.kind, TyKind::Infer) && ty.hi() <= pat.hi() {
                return Some((pat, nesting));
            }
            self.is(pat.hi(), ty.lo(), ": ")?;
            Some((pat.to(ty), nesting.max(self.ty(&param.ty)?)))
        })?;
        Some(params.max(self.expr(body)?).deeper())
    }

    fn path(&self, path: &Path, is_expr: bool) -> Option<Nesting> {
        let mut end = path.span.lo();
        let mut nesting = NOT_NESTED;
        let mut has_name = false;
        for (i, segment) in path.segments.iter().enumerate() {
            if segment.ident.name == kw::PathRoot {
                has_name = true;
                continue;
            }
            let name = segment.ident.span;
            self.is(end, name.lo(), if i > 0 || has_name { "::" } else { "" })?;
            end = name.hi();
            if let Some(args) = segment.args.as_deref() {
                nesting = nesting.max(self.generic_args(args, end, is_expr)?);
                end = args.span().hi();
            }
        }
        (end == path.span.hi()).then_some(nesting)
    }

    /// `<..>` from `lo`, with a `::` before it in expressions.
    fn generic_args(&self, args: &GenericArgs, lo: BytePos, is_expr: bool) -> Option<Nesting> {
        let GenericArgs::AngleBracketed(args) = args else {
            return None;
        };
        let start = args.args.first()?.span().lo();
        self.is(lo, start, if is_expr { "::<" } else { "<" })?;
        let end = args.span.hi() - BytePos(1);
        self.list(&args.args, start, end, |arg| match arg {
            AngleBracketedArg::Arg(GenericArg::Lifetime(lifetime)) => {
                Some((lifetime.ident.span, NOT_NESTED))
            }
            AngleBracketedArg::Arg(GenericArg::Type(ty)) => Some((ty.span, self.ty(ty)?)),
            _ => None,
        })
    }

    fn ty(&self, ty: &Ty) -> Option<Nesting> {
        let (lo, hi) = (ty.span.lo(), ty.span.hi());
        match &ty.kind {
            TyKind::Path(None, path) => self.path(path, false),
            TyKind::Ref(lifetime, inner, mutability) => {
                let start = match lifetime {
                    Some(lifetime) => {
                        let span = lifetime.ident.span;
                        self.is(lo, span.lo(), "&")?;
                        self.is(span.hi(), span.hi() + BytePos(1), " ")?;
                        span.hi() + BytePos(1)
                    }
                    None => {
                        self.is(lo, lo + BytePos(1), "&")?;
                        lo + BytePos(1)
                    }
                };
                let is_mut = *mutability == Mutability::Mut;
                self.is(start, inner.span.lo(), if is_mut { "mut " } else { "" })?;
                self.ty(inner)
            }
            TyKind::Slice(inner) => {
                self.is(lo, inner.span.lo(), "[")?;
                self.is(inner.span.hi(), hi, "]")?;
                Some(self.ty(inner)?.deeper())
            }
            TyKind::Array(inner, len) => {
                self.is(lo, inner.span.lo(), "[")?;
                self.is(inner.span.hi(), len.value.span.lo(), "; ")?;
                self.is(len.value.span.hi(), hi, "]")?;
                Some(self.ty(inner)?.max(self.expr(&len.value)?))
            }
            TyKind::Tup(items) if items.len() != 1 => {
                let (start, end) = (lo + BytePos(1), hi - BytePos(1));
                self.is(lo, start, "(")?;
                if (end - start).to_usize() > self.config.fn_call_width() {
                    return None;
                }
                self.list(items, start, end, |ty| Some((ty.span, self.ty(ty)?)))
            }
            TyKind::Never => self.is(lo, hi, "!").map(|()| NOT_NESTED),
            TyKind::Infer => self.is(lo, hi, "_").map(|()| NOT_NESTED),
            _ => None,
        }
    }

    fn pat(&self, pat: &Pat) -> Option<Nesting> {
        let (lo, hi) = (pat.span.lo(), pat.span.hi());
        match &pat.kind {
            PatKind::Wild => Some(NOT_NESTED),
            PatKind::Ident(BindingMode(by_ref, mutability), name, None) => {
                let prefix = match (by_ref, mutability) {
                    (ByRef::No, Mutability::Not) => "",
                    (ByRef::No, Mutability::Mut) => "mut ",
                    (ByRef::Yes(ast::Pinnedness::Not, Mutability::Not), Mutability::Not) => "ref ",
                    _ => return None,
                };
                self.is(lo, name.span.lo(), prefix)?;
                (name.span.hi() == hi).then_some(NOT_NESTED)
            }
            PatKind::Path(None, path) => self.path(path, true),
            PatKind::Expr(expr) if matches!(expr.kind, ExprKind::Lit(_)) => Some(NOT_NESTED),
            PatKind::Ref(inner, ast::Pinnedness::Not, mutability) => {
                self.is(lo, inner.span.lo(), borrow(*mutability))?;
                self.pat(inner)
            }
            PatKind::Tuple(items) if items.len() > 1 => self.pats(items, lo, hi),
            PatKind::TupleStruct(None, path, items) if !items.is_empty() => {
                let nesting = self.path(path, true)?;
                Some(nesting.max(self.pats(items, path.span.hi(), hi)?))
            }
            _ => None,
        }
    }

    /// Patterns with their parentheses.
    fn pats(&self, pats: &[Pat], lo: BytePos, hi: BytePos) -> Option<Nesting> {
        let (start, end) = (lo + BytePos(1), hi - BytePos(1));
        self.is(lo, start, "(")?;
        self.list(pats, start, end, |pat| {
            if matches!(pat.kind, PatKind::Rest) {
                return Some((pat.span, NOT_NESTED));
            }
            Some((pat.span, self.pat(pat)?))
        })
    }

    fn local(&self, local: &ast::Local) -> Option<Nesting> {
        let LocalKind::Init(value) = &local.kind else {
            return None;
        };
        if !local.attrs.is_empty() || local.super_.is_some() {
            return None;
        }
        self.is(local.span.lo(), local.pat.span.lo(), "let ")?;
        let mut nesting = self.pat(&local.pat)?;
        let mut end = local.pat.span.hi();
        if let Some(ty) = &local.ty {
            self.is(end, ty.span.lo(), ": ")?;
            nesting = nesting.max(self.ty(ty)?);
            end = ty.span.hi();
        }
        self.is(end, value.span.lo(), " = ")?;
        self.is(value.span.hi(), local.span.hi(), ";")?;
        Some(nesting.max(self.expr(value)?))
    }
}

fn borrow(mutability: Mutability) -> &'static str {
    match mutability {
        Mutability::Not => "&",
        Mutability::Mut => "&mut ",
    }
}

/// Lays out what is said to stay as it is, to see whether that is so.
#[cfg(debug_assertions)]
mod check {
    use std::cell::Cell;

    use super::RewriteResult;

    thread_local! {
        static IS_RUNNING: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn is_running() -> bool {
        IS_RUNNING.get()
    }

    pub(super) fn is_same(text: &str, lay_out: impl FnOnce() -> RewriteResult) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                IS_RUNNING.set(false);
            }
        }
        let layout = {
            IS_RUNNING.set(true);
            let _reset = Reset;
            lay_out()
        };
        if layout.as_deref().ok() != Some(text) {
            eprintln!("not unchanged: {text}\n{layout:?}");
        }
        assert_eq!(layout.as_deref().ok(), Some(text));
    }
}

#[cfg(not(debug_assertions))]
mod check {
    pub(super) fn is_running() -> bool {
        false
    }
}

/// `text` if there is any, or the result of `lay_out`.
pub(crate) fn or_lay_out(
    text: Option<String>,
    lay_out: impl FnOnce() -> RewriteResult,
) -> RewriteResult {
    match text {
        Some(text) => {
            #[cfg(debug_assertions)]
            check::is_same(&text, lay_out);
            Ok(text)
        }
        None => lay_out(),
    }
}
