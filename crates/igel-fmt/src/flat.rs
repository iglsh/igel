//! Finds expressions, types and patterns on one line that their layout would not change, without
//! laying them out: most code is formatted already, and what is short stays on its line.
//!
//! This has to know how everything it accepts is laid out, so it accepts only what is simple. The
//! debug build lays out all of it nevertheless and compares.

pub(crate) mod lines;

use crate::config::{
    Config, FloatLiteralTrailingZero, HexLiteralCase, IndentStyle, SeparatorPlace, SeparatorTactic,
    StyleEdition, TypeDensity,
};
use crate::macros::MacroArg;
use crate::rewrite::{RewriteContext, RewriteResult};
use crate::shape::Shape;
use crate::syntax::ast::{
    self, AngleBracketedArg, BindingMode, ByRef, CaptureBy, ClosureBinder, Expr, ExprKind, FnRetTy,
    GenericArg, GenericArgs, LocalKind, Movability, Mutability, Pat, PatKind, Path, StructRest, Ty,
    TyKind,
};
use crate::syntax::span::{BytePos, Span};
use crate::syntax::symbol::kw;
use crate::syntax::token::Delimiter;
use crate::utils::{is_printable_ascii, mk_sp};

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

pub(crate) fn unchanged_macro(
    mac: &ast::MacCall,
    context: &RewriteContext<'_>,
    shape: Shape,
) -> Option<String> {
    unchanged(mac.span(), context, shape, |line| line.macro_call(mac))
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
    need: impl FnOnce(&Line<'_, '_>) -> Option<Need>,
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
        context,
    };
    if !is_printable_ascii(text) {
        return None;
    }
    let need = need(&line)?;
    let indented = context.budget(shape.indent.width());
    (len + need.extra <= width && need.indented <= indented).then(|| text.to_owned())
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

/// The width the layout asks for, apart from that of the text itself.
#[derive(Clone, Copy)]
struct Need {
    /// More than the text has.
    extra: usize,
    /// From the indentation on. What is in a list is also laid out for the case that the list needs
    /// several lines, with more indentation.
    indented: usize,
}

const NO_NEED: Need = Need {
    extra: 0,
    indented: 0,
};

impl Need {
    fn and(self, other: Need) -> Need {
        Need {
            extra: self.extra.max(other.extra),
            indented: self.indented.max(other.indented),
        }
    }

    fn with_extra(self, extra: usize) -> Need {
        Need {
            extra: self.extra.max(extra),
            ..self
        }
    }
}

struct Line<'a, 'c> {
    source: &'a [u8],
    config: &'a Config,
    context: &'a RewriteContext<'c>,
}

impl Line<'_, '_> {
    /// For something `len` wide on a line of its own, followed by a comma.
    fn indented(&self, len: BytePos, need: Need) -> Need {
        let len = (len.to_usize() + need.extra).max(need.indented);
        Need {
            extra: need.extra,
            indented: len + self.config.tab_spaces() + 1,
        }
    }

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
        item: impl Fn(&T) -> Option<(Span, Need)>,
    ) -> Option<Need> {
        let mut end = lo;
        let mut need = NO_NEED;
        for (i, element) in items.into_iter().enumerate() {
            let (span, inner) = item(element)?;
            self.is(end, span.lo(), if i == 0 { "" } else { ", " })?;
            end = span.hi();
            need = need.and(self.indented(span.hi() - span.lo(), inner));
        }
        (end == hi).then_some(need)
    }

    fn exprs(&self, exprs: &[Box<Expr>], lo: BytePos, hi: BytePos) -> Option<Need> {
        self.list(exprs, lo, hi, |expr| Some((expr.span, self.expr(expr)?)))
    }

    /// The arguments with their parentheses.
    fn args(&self, args: &[Box<Expr>], lo: BytePos, hi: BytePos) -> Option<Need> {
        let (start, end) = (lo + BytePos(1), hi - BytePos(1));
        self.is(lo, start, "(")?;
        self.is(end, hi, ")")?;
        let is_limited = !matches!(
            args,
            [arg] if matches!(arg.kind, ExprKind::Lit(_) | ExprKind::Path(..))
        );
        if is_limited && (end - start).to_usize() > self.config.fn_call_width() {
            return None;
        }
        self.exprs(args, start, end)
    }

    fn expr(&self, expr: &Expr) -> Option<Need> {
        let (lo, hi) = (expr.span.lo(), expr.span.hi());
        if !expr.attrs.is_empty() {
            return None;
        }
        let prefixed = |prefix: &str, inner: &Expr| {
            self.is(lo, inner.span.lo(), prefix)?;
            self.expr(inner)
        };
        match &expr.kind {
            ExprKind::Lit(_) | ExprKind::Underscore => Some(NO_NEED),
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
                let need = self.expr(callee)?;
                Some(need.and(self.args(args, callee.span.hi(), hi)?))
            }
            ExprKind::Binary(op, left, right) => {
                let is_let = |expr: &Expr| matches!(expr.kind, ExprKind::Let(..));
                if is_let(left) || is_let(right) {
                    return None;
                }
                self.is(left.span.hi(), op.span.lo(), " ")?;
                self.is(op.span.hi(), right.span.lo(), " ")?;
                Some(self.expr(left)?.and(self.expr(right)?))
            }
            ExprKind::Cast(inner, ty) => {
                self.is(inner.span.hi(), ty.span.lo(), " as ")?;
                Some(self.expr(inner)?.and(self.ty(ty)?))
            }
            ExprKind::Index(base, index, _) => {
                self.is(base.span.hi(), index.span.lo(), "[")?;
                self.is(index.span.hi(), hi, "]")?;
                Some(self.expr(base)?.and(self.expr(index)?))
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
                Some(prefixed("[", value)?.and(self.expr(&count.value)?))
            }
            ExprKind::Range(left, right, limits) => {
                let mut need = NO_NEED;
                let (mut start, mut end) = (lo, hi);
                if let Some(left) = left {
                    if self.text(left.span.lo(), left.span.hi()).ends_with(b".") {
                        return None;
                    }
                    need = self.expr(left)?;
                    start = left.span.hi();
                }
                if let Some(right) = right {
                    // `.. ..`
                    if matches!(right.kind, ExprKind::Range(..)) {
                        return None;
                    }
                    need = need.and(self.expr(right)?);
                    end = right.span.lo();
                }
                self.is(start, end, limits.as_str())?;
                Some(need)
            }
            ExprKind::Block(block, None) if matches!(block.rules, ast::BlockCheckMode::Default) => {
                self.is(lo, hi, "{}").map(|()| NO_NEED)
            }
            ExprKind::MacCall(mac) => self.macro_call(mac),
            ExprKind::Struct(literal) => self.struct_literal(literal, expr.span),
            ExprKind::Ret(None) => Some(NO_NEED),
            ExprKind::Ret(Some(inner)) => prefixed("return ", inner),
            ExprKind::Continue(None) | ExprKind::Break(None, None) => Some(NO_NEED),
            ExprKind::Assign(left, right, _) => {
                self.is(left.span.hi(), right.span.lo(), " = ")?;
                Some(self.expr(left)?.and(self.expr(right)?))
            }
            ExprKind::AssignOp(op, left, right) => {
                self.is(left.span.hi(), op.span.lo(), " ")?;
                self.is(op.span.hi(), right.span.lo(), " ")?;
                Some(self.expr(left)?.and(self.expr(right)?))
            }
            ExprKind::Let(pat, value, _) => {
                self.is(lo, pat.span.lo(), "let ")?;
                self.is(pat.span.hi(), value.span.lo(), " = ")?;
                Some(self.pat(pat)?.and(self.expr(value)?))
            }
            ExprKind::Closure(closure) => self.closure(closure, expr.span),
            _ => None,
        }
    }

    /// Fields, method calls and the like on one another.
    fn chain(&self, expr: &Expr) -> Option<Need> {
        let mut need = NO_NEED;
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
                            need = need.and(self.generic_args(args, name.hi(), true)?);
                            args.span().hi()
                        }
                        None => name.hi(),
                    };
                    need = need.and(self.args(&call.args, end, hi)?);
                    links += 1;
                    &call.receiver
                }
                _ => break,
            };
            if !receiver.attrs.is_empty() {
                return None;
            }
            need = need.and(self.indented(hi - receiver.span.hi(), need));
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
            // Every `?` at the end is reserved for three times.
            need = need.with_extra(2 * last_tries);
        }
        Some(need.and(self.expr(root)?))
    }

    fn struct_literal(&self, literal: &ast::StructExpr, span: Span) -> Option<Need> {
        if literal.qself.is_some() {
            return None;
        }
        let path_need = self.path(&literal.path, true)?;
        let is_empty = literal.fields.is_empty();
        let mut need = NO_NEED;
        let mut rest = None;
        match &literal.rest {
            StructRest::None if is_empty => {
                self.is(literal.path.span.hi(), span.hi(), " {}")?;
                return Some(path_need);
            }
            StructRest::None => {}
            StructRest::Rest(_) => return None,
            StructRest::Base(base) => {
                if matches!(base.kind, ExprKind::Range(..)) {
                    return None;
                }
                need = self.expr(base)?;
                rest = Some(mk_sp(
                    BytePos(base.span.lo().0.checked_sub(2)?),
                    base.span.hi(),
                ));
                self.is(rest?.lo(), base.span.lo(), "..")?;
            }
        }
        let fields = self.fields(&literal.path, &literal.fields, rest, span, |field| {
            if !field.attrs.is_empty() {
                return None;
            }
            if field.is_shorthand {
                return Some((field.span, NO_NEED));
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
        Some(fields.and(path_need).and(need))
    }

    /// What follows the path of a literal or pattern, with `rest` as the last of the fields.
    fn fields<T>(
        &self,
        path: &Path,
        fields: &[T],
        rest: Option<Span>,
        span: Span,
        field: impl Fn(&T) -> Option<(Span, Need)>,
    ) -> Option<Need> {
        // 3 = ` { `, 2 = ` }`
        let start = path.span.hi() + BytePos(3);
        let end = BytePos(span.hi().0.checked_sub(2)?);
        self.is(path.span.hi(), start, " { ")?;
        self.is(end, span.hi(), " }")?;
        if (end - start).to_usize() > self.config.struct_lit_width() {
            return None;
        }
        let fields_end = match rest {
            Some(rest) => {
                (rest.hi() == end).then_some(())?;
                if fields.is_empty() {
                    (rest.lo() == start).then_some(())?;
                    return Some(NO_NEED);
                }
                let fields_end = BytePos(rest.lo().0.checked_sub(2)?);
                self.is(fields_end, rest.lo(), ", ")?;
                fields_end
            }
            None => end,
        };
        self.list(fields, start, fields_end, field)
    }

    fn macro_call(&self, mac: &ast::MacCall) -> Option<Need> {
        let name_end = mac.path.span.hi();
        let (start, end) = (mac.args.dspan.open.hi(), mac.args.dspan.close.lo());
        let (opening, limit) = match mac.args.delim {
            Delimiter::Parenthesis => ("!(", self.config.fn_call_width()),
            Delimiter::Bracket => ("![", self.config.array_width()),
            Delimiter::Brace => return None,
        };
        self.is(name_end, start, opening)?;
        self.path(&mac.path, true)?;
        let name = self.context.snippet(mac.path.span);
        let is_changed = name == "lazy_static"
            || name == "vec" && mac.args.delim == Delimiter::Parenthesis
            || mac.path.segments.iter().any(|s| s.args.is_some());
        if is_changed || self.context.skip_context.macros.skip(name) {
            return None;
        }
        if mac.args.tokens.is_empty() {
            return (start == end).then_some(NO_NEED);
        }
        let parsed = self.context.report.macro_args(self.context, mac)?;
        if parsed.vec_with_semi || parsed.trailing_comma {
            return None;
        }
        let is_limited = !matches!(
            &parsed.args[..],
            [MacroArg::Expr(arg)] if matches!(arg.kind, ExprKind::Lit(_) | ExprKind::Path(..))
        );
        if is_limited && (end - start).to_usize() > limit {
            return None;
        }
        self.list(&parsed.args, start, end, |arg| match arg {
            MacroArg::Expr(expr) => Some((expr.span, self.expr(expr)?)),
            MacroArg::Ty(ty) => Some((ty.span, self.ty(ty)?)),
            MacroArg::Pat(pat) => Some((pat.span, self.pat(pat)?)),
            MacroArg::Keyword(_, span) => Some((*span, NO_NEED)),
            MacroArg::Item(_) => None,
        })
    }

    fn closure(&self, closure: &ast::Closure, span: Span) -> Option<Need> {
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
        let params = self.params(&closure.fn_decl.inputs, params_start, params_end)?;
        // 4 = " {" and more that is reserved after the parameters
        Some(params.and(self.expr(body)?).with_extra(4))
    }

    fn params(&self, params: &[ast::Param], lo: BytePos, hi: BytePos) -> Option<Need> {
        self.list(params, lo, hi, |param| {
            if !param.attrs.is_empty() {
                return None;
            }
            let need = self.pat(&param.pat)?;
            let (pat, ty) = (param.pat.span, param.ty.span);
            if matches!(param.ty.kind, TyKind::Infer) && ty.hi() <= pat.hi() {
                return Some((pat, need));
            }
            self.is(pat.hi(), ty.lo(), ": ")?;
            Some((pat.to(ty), need.and(self.ty(&param.ty)?)))
        })
    }

    fn path(&self, path: &Path, is_expr: bool) -> Option<Need> {
        let mut end = path.span.lo();
        let mut need = NO_NEED;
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
                need = need.and(self.generic_args(args, end, is_expr)?);
                end = args.span().hi();
            }
        }
        (end == path.span.hi()).then_some(need)
    }

    /// `<..>` from `lo`, with a `::` before it in expressions.
    fn generic_args(&self, args: &GenericArgs, lo: BytePos, is_expr: bool) -> Option<Need> {
        let GenericArgs::AngleBracketed(args) = args else {
            return None;
        };
        let start = args.args.first()?.span().lo();
        self.is(lo, start, if is_expr { "::<" } else { "<" })?;
        let end = args.span.hi() - BytePos(1);
        self.list(&args.args, start, end, |arg| match arg {
            AngleBracketedArg::Arg(GenericArg::Lifetime(lifetime)) => {
                Some((lifetime.ident.span, NO_NEED))
            }
            AngleBracketedArg::Arg(GenericArg::Type(ty)) => Some((ty.span, self.ty(ty)?)),
            _ => None,
        })
    }

    fn ty(&self, ty: &Ty) -> Option<Need> {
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
            TyKind::Ptr(inner, mutability) => {
                let prefix = match mutability {
                    Mutability::Mut => "*mut ",
                    Mutability::Not => "*const ",
                };
                self.is(lo, inner.span.lo(), prefix)?;
                self.ty(inner)
            }
            TyKind::Slice(inner) => {
                self.is(lo, inner.span.lo(), "[")?;
                self.is(inner.span.hi(), hi, "]")?;
                Some(self.ty(inner)?.with_extra(4))
            }
            TyKind::Array(inner, len) => {
                self.is(lo, inner.span.lo(), "[")?;
                self.is(inner.span.hi(), len.value.span.lo(), "; ")?;
                self.is(len.value.span.hi(), hi, "]")?;
                Some(self.ty(inner)?.and(self.expr(&len.value)?))
            }
            TyKind::Tup(items) if items.len() != 1 => {
                let (start, end) = (lo + BytePos(1), hi - BytePos(1));
                self.is(lo, start, "(")?;
                if (end - start).to_usize() > self.config.fn_call_width() {
                    return None;
                }
                self.list(items, start, end, |ty| Some((ty.span, self.ty(ty)?)))
            }
            TyKind::Never => self.is(lo, hi, "!").map(|()| NO_NEED),
            TyKind::Infer => self.is(lo, hi, "_").map(|()| NO_NEED),
            _ => None,
        }
    }

    fn pat(&self, pat: &Pat) -> Option<Need> {
        let (lo, hi) = (pat.span.lo(), pat.span.hi());
        match &pat.kind {
            PatKind::Wild => Some(NO_NEED),
            PatKind::Ident(BindingMode(by_ref, mutability), name, None) => {
                let prefix = match (by_ref, mutability) {
                    (ByRef::No, Mutability::Not) => "",
                    (ByRef::No, Mutability::Mut) => "mut ",
                    (ByRef::Yes(ast::Pinnedness::Not, Mutability::Not), Mutability::Not) => "ref ",
                    _ => return None,
                };
                self.is(lo, name.span.lo(), prefix)?;
                (name.span.hi() == hi).then_some(NO_NEED)
            }
            PatKind::Path(None, path) => self.path(path, true),
            PatKind::Expr(expr) if matches!(expr.kind, ExprKind::Lit(_)) => Some(NO_NEED),
            PatKind::Ref(inner, ast::Pinnedness::Not, mutability) => {
                self.is(lo, inner.span.lo(), borrow(*mutability))?;
                self.pat(inner)
            }
            PatKind::Rest => Some(NO_NEED),
            PatKind::Paren(inner) => {
                self.is(lo, inner.span.lo(), "(")?;
                self.is(inner.span.hi(), hi, ")")?;
                self.pat(inner)
            }
            PatKind::Or(pats) => {
                let mut need = NO_NEED;
                let mut end = lo;
                for (i, pat) in pats.iter().enumerate() {
                    self.is(end, pat.span.lo(), if i == 0 { "" } else { " | " })?;
                    end = pat.span.hi();
                    need = need.and(self.pat(pat)?);
                }
                (end == hi).then_some(need)
            }
            PatKind::Slice(items) => {
                let (start, end) = (lo + BytePos(1), hi - BytePos(1));
                self.is(lo, start, "[")?;
                self.is(end, hi, "]")?;
                if (end - start).to_usize() > self.config.array_width() {
                    return None;
                }
                self.list(items, start, end, |pat| Some((pat.span, self.pat(pat)?)))
            }
            PatKind::Struct(None, path, fields, rest) => {
                let path_need = self.path(path, true)?;
                if fields.is_empty() && matches!(rest, ast::PatFieldsRest::None) {
                    self.is(path.span.hi(), hi, " {}")?;
                    return Some(path_need);
                }
                let rest = match rest {
                    ast::PatFieldsRest::Rest(span) => Some(*span),
                    ast::PatFieldsRest::None => None,
                };
                let fields = self.fields(path, fields, rest, pat.span, |field| {
                    if !field.attrs.is_empty() {
                        return None;
                    }
                    let need = self.pat(&field.pat)?;
                    if !field.is_shorthand {
                        self.is(field.ident.span.hi(), field.pat.span.lo(), ": ")?;
                    }
                    Some((field.span, need))
                })?;
                // 4 = `, ..`
                let extra = if rest.is_some() { 4 } else { 0 };
                Some(fields.and(path_need).with_extra(extra))
            }
            PatKind::Tuple(items) if items.len() > 1 => self.pats(items, lo, hi),
            PatKind::TupleStruct(None, path, items) if !items.is_empty() => {
                let need = self.path(path, true)?;
                Some(need.and(self.pats(items, path.span.hi(), hi)?))
            }
            _ => None,
        }
    }

    /// Patterns with their parentheses.
    fn pats(&self, pats: &[Pat], lo: BytePos, hi: BytePos) -> Option<Need> {
        let (start, end) = (lo + BytePos(1), hi - BytePos(1));
        self.is(lo, start, "(")?;
        self.is(end, hi, ")")?;
        self.list(pats, start, end, |pat| Some((pat.span, self.pat(pat)?)))
    }

    fn local(&self, local: &ast::Local) -> Option<Need> {
        let LocalKind::Init(value) = &local.kind else {
            return None;
        };
        if !local.attrs.is_empty() || local.super_.is_some() {
            return None;
        }
        self.is(local.span.lo(), local.pat.span.lo(), "let ")?;
        let mut need = self.pat(&local.pat)?;
        let mut end = local.pat.span.hi();
        if let Some(ty) = &local.ty {
            self.is(end, ty.span.lo(), ": ")?;
            need = need.and(self.ty(ty)?);
            end = ty.span.hi();
        }
        self.is(end, value.span.lo(), " = ")?;
        self.is(value.span.hi(), local.span.hi(), ";")?;
        Some(need.and(self.expr(value)?))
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

#[cfg(debug_assertions)]
pub(crate) fn check_unchanged(text: &str, lay_out: impl FnOnce() -> RewriteResult) {
    check::is_same(text, lay_out);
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
