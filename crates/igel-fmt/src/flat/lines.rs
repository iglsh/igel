//! The same for statements of several lines: every piece on one line is checked as such, and
//! what is between the pieces has to be what the layout puts there.
//!
//! Some choices depend on whether something would look better elsewhere, for example on the next
//! line. There the pieces have to fit with more indentation as well, so that both are the same.

use std::collections::HashMap;

use super::{Line, NO_NEED, Need, has_simple_style};
use crate::closures::args_have_closure;
use crate::config::{ControlBraceStyle, MatchArmLeadingPipe};
use crate::expr::{can_be_overflowed_expr, is_simple_expr};
use crate::matches::can_flatten_block_around_this;
use crate::rewrite::RewriteContext;
use crate::shape::Indent;
use crate::spanned::Spanned;
use crate::syntax::ast::{
    self, Block, BlockCheckMode, CaptureBy, ClosureBinder, Expr, ExprKind, FnRetTy, ForLoopKind,
    MatchKind, Movability, StmtKind, StructRest,
};
use crate::syntax::span::{BytePos, Span};
use crate::utils::{is_printable_ascii, semicolon_for_stmt};

/// Statements found to be too complicated for this, by where they start, with the least additional
/// indentation it was tried with.
pub(crate) type Complicated = HashMap<BytePos, usize>;

/// By how much a statement of several lines has to be indented more, if nothing else about it
/// changes.
pub(crate) fn missing_indent(
    stmt: &ast::Stmt,
    span: Span,
    context: &RewriteContext<'_>,
    indent: Indent,
    complicated: &mut Complicated,
) -> Option<usize> {
    let is_candidate = matches!(
        stmt.kind,
        StmtKind::Let(_) | StmtKind::Expr(_) | StmtKind::Semi(_)
    );
    if !is_candidate
        || super::check::is_running()
        || indent.alignment > 0
        || !has_simple_style(context.config)
        || !has_simple_blocks(context)
    {
        return None;
    }
    let source = context.snippet_provider.entire_snippet().as_bytes();
    let before = &source[..span.lo().to_usize()];
    let source_indent = before.iter().rev().take_while(|b| **b == b' ').count();
    let deeper = indent.block_indent.checked_sub(source_indent)?;
    let mut lines = Lines {
        line: Line {
            source,
            config: context.config,
            context,
        },
        complicated,
    };
    let at = At {
        indent: source_indent,
        deeper,
    };
    lines.stmt(stmt, span, at)?;
    Some(deeper)
}

/// With more spaces before all lines but the first.
pub(crate) fn indented(text: &str, spaces: usize) -> String {
    let mut result = String::with_capacity(text.len() + text.len() / 8);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            result.push('\n');
            if !line.is_empty() {
                result.extend(std::iter::repeat_n(' ', spaces));
            }
        }
        result.push_str(line);
    }
    result
}

fn has_simple_blocks(context: &RewriteContext<'_>) -> bool {
    let config = context.config;
    config.control_brace_style() == ControlBraceStyle::AlwaysSameLine
        && config.match_arm_blocks()
        && config.match_arm_indent()
        && config.match_arm_leading_pipes() == MatchArmLeadingPipe::Never
        && !config.match_block_trailing_comma()
        && config.trailing_semicolon()
        && config.blank_lines_upper_bound() >= 1
        && config.blank_lines_lower_bound() == 0
        && !config.hard_tabs()
        && !config.wrap_comments()
        && !config.normalize_comments()
        && config.combine_control_expr()
}

/// The indentation of the line something starts on.
#[derive(Clone, Copy)]
struct At {
    indent: usize,
    /// How much more there could be.
    deeper: usize,
}

struct Lines<'a, 'c> {
    line: Line<'a, 'c>,
    complicated: &'a mut Complicated,
}

impl Lines<'_, '_> {
    fn is_one_line(&self, span: Span) -> bool {
        memchr::memchr(b'\n', self.line.text(span.lo(), span.hi())).is_none()
    }

    /// Whether something on one line fits at this column with `reserved` columns after it.
    fn fits(&self, span: Span, need: Need, column: usize, at: At, reserved: usize) -> Option<()> {
        let max_width = self.line.config.max_width().checked_sub(at.deeper)?;
        let len = (span.hi() - span.lo()).to_usize();
        let does_fit = column + len + need.extra + reserved <= max_width
            && at.indent + need.indented <= max_width
            && is_printable_ascii(self.line.context.snippet(span));
        does_fit.then_some(())
    }

    /// What separates the lines of statements, arms and the like: at most one empty line, and
    /// comments on their own lines.
    fn is_line_break(&self, lo: BytePos, hi: BytePos, indent: usize, gap: Gap) -> Option<()> {
        let mut lines = self.line.text(lo, hi).split(|b| *b == b'\n');
        let first = lines.next()?;
        let mut follows_comment = false;
        if !first.is_empty() {
            let is_comment = first.starts_with(b" // ") && !first.last()?.is_ascii_whitespace();
            if gap != Gap::Stmt || !is_comment || !first.is_ascii() {
                return None;
            }
            follows_comment = true;
        }
        let mut lines = lines.peekable();
        lines.peek()?;
        let mut is_after_empty = gap == Gap::First;
        let mut has_comment = false;
        while let Some(line) = lines.next() {
            if lines.peek().is_none() {
                return is_spaces(line, indent);
            }
            if line.is_empty() {
                if is_after_empty || gap == Gap::Args || (has_comment && gap == Gap::List) {
                    return None;
                }
                is_after_empty = true;
                follows_comment = false;
                continue;
            }
            let (spaces, text) = line.split_at_checked(indent)?;
            is_spaces(spaces, indent)?;
            let is_comment =
                text.starts_with(b"//") && !text.last()?.is_ascii_whitespace() && text.is_ascii();
            if !is_comment || follows_comment {
                return None;
            }
            is_after_empty = false;
            has_comment = true;
        }
        None
    }

    /// The next line with `text` after its indentation.
    fn is_next_line(&self, lo: BytePos, hi: BytePos, indent: usize, text: &str) -> Option<()> {
        let gap = self.line.text(lo, hi);
        let spaces = gap.strip_prefix(b"\n")?.strip_suffix(text.as_bytes())?;
        is_spaces(spaces, indent)
    }

    fn stmt(&mut self, stmt: &ast::Stmt, span: Span, at: At) -> Option<()> {
        let result = self.new_stmt(stmt, span, at);
        if result.is_none() && !self.is_one_line(span) {
            let least = self.complicated.entry(span.lo()).or_insert(at.deeper);
            *least = at.deeper.min(*least);
        }
        result
    }

    fn new_stmt(&mut self, stmt: &ast::Stmt, span: Span, at: At) -> Option<()> {
        if let Some(deeper) = self.complicated.get(&span.lo())
            && at.deeper >= *deeper
        {
            return None;
        }
        match &stmt.kind {
            StmtKind::Let(local) => self.local(local, at),
            StmtKind::Expr(expr) | StmtKind::Semi(expr) => {
                let has_semicolon = semicolon_for_stmt(self.line.context, stmt, false);
                let is_jump = is_jump(expr);
                if is_jump && !has_semicolon || span.lo() != expr.span.lo() {
                    return None;
                }
                let end = if has_semicolon { ";" } else { "" };
                self.line.is(expr.span.hi(), span.hi(), end)?;
                let reserved = end.len() + usize::from(is_jump);
                self.expr(expr, at.indent, at, reserved)
            }
            StmtKind::MacCall(call) => {
                if !call.attrs.is_empty() || call.mac.span().lo() != span.lo() {
                    return None;
                }
                self.line.is(call.mac.span().hi(), span.hi(), ";")?;
                let need = self.line.macro_call(&call.mac)?;
                self.fits(call.mac.span(), need, at.indent, at, 1)
            }
            StmtKind::Item(_) | StmtKind::Empty => None,
        }
    }

    fn local(&mut self, local: &ast::Local, at: At) -> Option<()> {
        if self.is_one_line(local.span) {
            let need = self.line.local(local)?;
            return self.fits(local.span, need, at.indent, at, 0);
        }
        let (value, other) = local.kind.init_else_opt()?;
        if !local.attrs.is_empty() || local.super_.is_some() {
            return None;
        }
        let (lo, start) = (local.span.lo(), value.span.lo());
        self.line.is(lo, local.pat.span.lo(), "let ")?;
        let mut need = self.line.pat(&local.pat)?;
        let mut end = local.pat.span.hi();
        if let Some(ty) = &local.ty {
            self.line.is(end, ty.span.lo(), ": ")?;
            need = need.and(self.line.ty(ty)?);
            end = ty.span.hi();
        }
        let mut value_end = local.span.hi();
        if let Some(block) = other {
            value_end = block.span.lo();
            let has_multi_line_value = !self.is_one_line(value.span);
            let is_after_close = self.is_after_close(value.span.hi(), at.indent);
            if has_multi_line_value && !is_after_close {
                let gap = (value.span.hi(), value_end);
                self.is_next_line(gap.0, gap.1, at.indent, "else ")?;
            } else {
                self.line.is(value.span.hi(), value_end, " else ")?;
            }
            // A short block goes on the line of the rest.
            if let Some(expr) = single_expr(block)
                && !has_multi_line_value
            {
                let len =
                    (expr.span.hi() - expr.span.lo()).to_usize() + (value_end - lo).to_usize();
                if len <= self.line.config.single_line_let_else_max_width() {
                    return None;
                }
            }
            self.block(block, value_end, at)?;
            self.line.is(block.span.hi(), local.span.hi(), ";")?;
            if self.is_one_line(value.span) {
                self.line.is(end, start, " = ")?;
                self.fits(Span::new(lo, start), need, at.indent, at, 2)?;
                let need = self.line.expr(value)?;
                let column = at.indent + (start - lo).to_usize();
                return self.fits(value.span, need, column, at, 9);
            }
        } else {
            self.line.is(value.span.hi(), value_end, ";")?;
        }
        // 2 = ` =`
        let sign_end = end + BytePos(2);
        self.line.is(end, sign_end, " =")?;
        self.fits(Span::new(lo, sign_end), need, at.indent, at, 0)?;
        let column = at.indent + (sign_end - lo).to_usize();
        self.assigned(value, sign_end, column, at, 1)
    }

    /// Whether something ends with a closing delimiter that has no more indentation than this.
    fn is_after_close(&self, hi: BytePos, indent: usize) -> bool {
        let text = self.line.text(BytePos(0), hi);
        let line = memchr::memrchr(b'\n', text).map_or(text, |i| &text[i + 1..]);
        line.len() > indent
            && line[..indent].iter().all(|b| *b == b' ')
            && !line[indent].is_ascii_whitespace()
            && matches!(line.last(), Some(b')' | b']' | b'}'))
    }

    /// What follows a `=` that ends at `lo`, in this column.
    fn assigned(
        &mut self,
        value: &Expr,
        lo: BytePos,
        column: usize,
        at: At,
        reserved: usize,
    ) -> Option<()> {
        let start = value.span.lo();
        if self.line.is(lo, start, " ").is_some() {
            return self.value(value, column + 1, at, reserved);
        }
        let indent = at.indent + self.line.config.tab_spaces();
        self.is_next_line(lo, start, indent, "")?;
        let len = (value.span.hi() - start).to_usize();
        let is_too_long = column + 1 + len + reserved > self.line.config.max_width();
        if !is_too_long || !self.is_one_line(value.span) {
            return None;
        }
        let need = self.line.expr(value)?;
        self.fits(value.span, need, indent, At { indent, ..at }, reserved)
    }

    /// The right side of an assignment, which can also be on the next line.
    fn value(&mut self, value: &Expr, column: usize, at: At, reserved: usize) -> Option<()> {
        let deeper = at.deeper + self.line.config.tab_spaces();
        self.expr(value, column, At { deeper, ..at }, reserved)
    }

    fn expr(&mut self, expr: &Expr, column: usize, at: At, reserved: usize) -> Option<()> {
        if self.is_one_line(expr.span) {
            let need = self.line.expr(expr)?;
            return self.fits(expr.span, need, column, at, reserved);
        }
        if !expr.attrs.is_empty() {
            return None;
        }
        let (lo, hi) = (expr.span.lo(), expr.span.hi());
        match &expr.kind {
            ExprKind::Block(block, None) => {
                self.is_not_joined(expr)?;
                if matches!(block.rules, BlockCheckMode::Unsafe(_)) {
                    // 7 = `unsafe `
                    let start = lo + BytePos(7);
                    self.line.is(lo, start, "unsafe ")?;
                    return self.stmts(block, start, at);
                }
                self.block(block, lo, at)
            }
            ExprKind::If(..) => {
                self.is_not_joined(expr)?;
                self.if_else(expr, column, at)
            }
            ExprKind::ForLoop(f) => {
                if f.label.is_some() || !matches!(f.kind, ForLoopKind::For) {
                    return None;
                }
                let (pat, iter) = (f.pat.span, f.iter.span);
                self.line.is(lo, pat.lo(), "for ")?;
                self.line.is(pat.hi(), iter.lo(), " in ")?;
                self.line.is(iter.hi(), f.body.span.lo(), " ")?;
                let need = self.line.pat(&f.pat)?.and(self.line.expr(&f.iter)?);
                self.fits(Span::new(lo, iter.hi()), need, column, at, 3)?;
                self.block(&f.body, f.body.span.lo(), at)
            }
            ExprKind::While(cond, body, None) => {
                self.line.is(lo, cond.span.lo(), "while ")?;
                self.condition(cond, column + 6, body, at)?;
                self.block(body, body.span.lo(), at)
            }
            ExprKind::Loop(body, None, _) => {
                self.line.is(lo, body.span.lo(), "loop ")?;
                self.block(body, body.span.lo(), at)
            }
            ExprKind::Match(cond, arms, MatchKind::Prefix) => {
                self.line.is(lo, cond.span.lo(), "match ")?;
                let need = self.line.expr(cond)?;
                self.fits(Span::new(lo, cond.span.hi()), need, column, at, 4)?;
                self.arms(arms, cond.span.hi(), hi, at)
            }
            ExprKind::Struct(literal) => self.struct_literal(literal, expr.span, column, at),
            ExprKind::Call(callee, args) => {
                let need = self.line.expr(callee)?;
                self.fits(callee.span, need, column, at, reserved + 2)?;
                let len = (callee.span.hi() - lo).to_usize();
                self.args(args, callee.span.hi(), hi, column, len, at, reserved)
            }
            ExprKind::Tup(items) if items.len() > 1 => {
                self.args(items, lo, hi, column, 0, at, reserved)
            }
            ExprKind::Binary(..) => self.operands(expr, column, at, reserved),
            ExprKind::MethodCall(_)
            | ExprKind::Try(_)
            | ExprKind::Await(..)
            | ExprKind::Field(..) => self.chain(expr, column, at, reserved),
            ExprKind::Ret(Some(inner)) => {
                self.line.is(lo, inner.span.lo(), "return ")?;
                self.expr(inner, column + 7, at, reserved)
            }
            ExprKind::Assign(left, right, _) => {
                let end = left.span.hi() + BytePos(2);
                self.line.is(left.span.hi(), end, " =")?;
                let need = self.line.expr(left)?;
                self.fits(left.span, need, column, at, reserved + 3)?;
                self.assigned(right, end, column + (end - lo).to_usize(), at, reserved)
            }
            _ => None,
        }
    }

    /// Too long to be put on one line, as short blocks can be.
    fn is_not_joined(&self, expr: &Expr) -> Option<()> {
        let limit = match &expr.kind {
            ExprKind::If(..) => self.line.config.single_line_if_else_max_width(),
            _ => self.line.config.max_width(),
        };
        let is_long = || {
            let mut left = limit + 5;
            let text = self.line.context.snippet(expr.span);
            text.lines().any(|line| {
                let len = line.trim_start().len() + 1;
                let is_too_long = len > left;
                left = left.saturating_sub(len);
                is_too_long
            })
        };
        let has_simple_block = |block: &Block| {
            matches!(
                &block.stmts[..],
                [] | [ast::Stmt {
                    kind: StmtKind::Expr(_),
                    ..
                }]
            )
        };
        let could_be = match &expr.kind {
            ExprKind::Block(block, _) => has_simple_block(block),
            ExprKind::If(_, block, Some(other)) => {
                has_simple_block(block)
                    && matches!(&other.kind, ExprKind::Block(block, _) if has_simple_block(block))
            }
            _ => false,
        };
        (!could_be || is_long()).then_some(())
    }

    fn if_else(&mut self, expr: &Expr, column: usize, at: At) -> Option<()> {
        let ExprKind::If(cond, block, other) = &expr.kind else {
            return None;
        };
        let lo = expr.span.lo();
        self.line.is(lo, cond.span.lo(), "if ")?;
        self.condition(cond, column + 3, block, at)?;
        self.block(block, block.span.lo(), at)?;
        let Some(other) = other else {
            return Some(());
        };
        if !other.attrs.is_empty() {
            return None;
        }
        self.line.is(block.span.hi(), other.span.lo(), " else ")?;
        match &other.kind {
            ExprKind::Block(block, None) => self.block(block, other.span.lo(), at),
            // 7 = `} else `
            ExprKind::If(..) => self.if_else(other, at.indent + 7, at),
            _ => None,
        }
    }

    /// With what is between it and the block. The brace is on a line of its own after a condition
    /// of several lines.
    fn condition(&mut self, cond: &Expr, column: usize, block: &Block, at: At) -> Option<()> {
        let (end, start) = (cond.span.hi(), block.span.lo());
        if self.is_one_line(cond.span) {
            self.line.is(end, start, " ")?;
            let need = self.line.expr(cond)?;
            return self.fits(cond.span, need, column, at, 4);
        }
        self.is_next_line(end, start, at.indent, "")?;
        self.operands(cond, column, at, 0)
    }

    /// Operands of the same operator, each on a line of its own.
    fn operands(&mut self, expr: &Expr, column: usize, at: At, reserved: usize) -> Option<()> {
        let ExprKind::Binary(top, ..) = &expr.kind else {
            return None;
        };
        let mut operands = Vec::new();
        let mut first = expr;
        while let ExprKind::Binary(op, left, right) = &first.kind
            && op.node == top.node
            && first.attrs.is_empty()
        {
            operands.push((op.span, &**right));
            first = left;
        }
        let is_let = |expr: &Expr| matches!(expr.kind, ExprKind::Let(..));
        let has_let = is_let(first) || operands.iter().any(|(_, operand)| is_let(operand));
        let has_let_chain = has_let && operands.len() > 1;
        let len: usize = self
            .line
            .context
            .snippet(expr.span)
            .lines()
            .map(|line| line.trim_ascii_start().len() + 1)
            .sum();
        let start = if at.deeper > 0 { at.indent } else { column };
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        let first_len = (first.span.hi() - first.span.lo()).to_usize();
        let is_too_long = start + len - 1 > self.line.config.max_width();
        if !(has_let_chain || is_too_long) || column + first_len <= inner.indent {
            return None;
        }
        let need = self.line.expr(first)?;
        self.fits(first.span, need, column, at, 0)?;
        let mut end = first.span.hi();
        for (op, operand) in operands.into_iter().rev() {
            self.is_next_line(end, op.lo(), inner.indent, "")?;
            self.line.is(op.hi(), operand.span.lo(), " ")?;
            let offset = (operand.span.lo() - op.lo()).to_usize();
            let need = self.line.expr(operand)?;
            self.fits(operand.span, need, inner.indent + offset, inner, reserved)?;
            end = operand.span.hi();
        }
        Some(())
    }

    /// Braces with statements in them.
    fn block(&mut self, block: &Block, lo: BytePos, at: At) -> Option<()> {
        if !matches!(block.rules, BlockCheckMode::Default) || block.span.lo() != lo {
            return None;
        }
        self.stmts(block, lo, at)
    }

    fn stmts(&mut self, block: &Block, lo: BytePos, at: At) -> Option<()> {
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        let mut end = lo + BytePos(1);
        self.line.is(lo, end, "{")?;
        let mut gap = Gap::First;
        for stmt in &block.stmts {
            let span = stmt.span();
            self.is_line_break(end, span.lo(), inner.indent, gap)?;
            self.stmt(stmt, span, inner)?;
            end = span.hi();
            gap = Gap::Stmt;
        }
        if gap == Gap::First {
            return None;
        }
        self.is_next_line(end, block.span.hi(), at.indent, "}")
    }

    fn arms(&mut self, arms: &[ast::Arm], cond_end: BytePos, hi: BytePos, at: At) -> Option<()> {
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        // 2 = ` {`
        let mut end = cond_end + BytePos(2);
        self.line.is(cond_end, end, " {")?;
        let mut gap = Gap::First;
        for arm in arms {
            let lo = arm.pat.span.lo();
            if !arm.attrs.is_empty() || self.line.text(lo, lo + BytePos(1)) == b"|" {
                return None;
            }
            self.is_line_break(end, lo, inner.indent, gap)?;
            let body = arm.body.as_deref()?;
            let start = body.span.lo();
            if !self.is_one_line(arm.pat.span) {
                let last_len = self.alternatives(&arm.pat, inner)?;
                if arm.guard.is_some() {
                    return None;
                }
                self.line.is(arm.pat.span.hi(), start, " => ")?;
                end = self.arm_body(body, inner.indent + last_len + 4, inner)?;
                gap = Gap::List;
                continue;
            }
            let mut need = self.line.pat(&arm.pat)?;
            let mut head_end = arm.pat.span.hi();
            if let Some(guard) = &arm.guard {
                let cond = guard.cond.span;
                if self.line.is(head_end, cond.lo(), " if ").is_none() {
                    end = self.guard_on_next_line(arm, &guard.cond, body, inner)?;
                    gap = Gap::List;
                    continue;
                }
                need = need.and(self.line.expr(&guard.cond)?);
                head_end = cond.hi();
            }
            self.line.is(head_end, start, " => ")?;
            self.fits(Span::new(lo, head_end), need, inner.indent, inner, 5)?;
            end = self.arm_body(body, inner.indent + (start - lo).to_usize(), inner)?;
            gap = Gap::List;
        }
        if gap == Gap::First {
            return None;
        }
        self.is_next_line(end, hi, at.indent, "}")
    }

    /// Patterns with `|` before each but the first, one per line. Gives the length of the last.
    fn alternatives(&self, pat: &ast::Pat, at: At) -> Option<usize> {
        let ast::PatKind::Or(pats) = &pat.kind else {
            return None;
        };
        let mut len = 0;
        let mut max_len = 0;
        let mut last_len = 0;
        let mut end = pat.span.lo();
        for (i, pat) in pats.iter().enumerate() {
            let mut column = at.indent;
            if i > 0 {
                self.is_next_line(end, pat.span.lo(), at.indent, "| ")?;
                column += 2;
            }
            let need = self.line.pat(pat)?;
            self.fits(pat.span, need, column, at, 5)?;
            end = pat.span.hi();
            last_len = (end - pat.span.lo()).to_usize();
            len += last_len + 3;
            max_len = max_len.max(last_len);
        }
        // Short ones fill the lines. 3 = ` | `, 5 = ` => {`
        let is_too_long = at.indent + len - 3 + 5 > self.line.config.max_width();
        (is_too_long && max_len > 20 && end == pat.span.hi()).then_some(last_len + 2)
    }

    /// The arm from its guard on, which is indented, with the `{` below the pattern.
    fn guard_on_next_line(
        &mut self,
        arm: &ast::Arm,
        cond: &Expr,
        body: &Expr,
        at: At,
    ) -> Option<BytePos> {
        let ExprKind::Block(block, None) = &body.kind else {
            return None;
        };
        let pat = arm.pat.span;
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        self.is_next_line(pat.hi(), cond.span.lo(), inner.indent, "if ")?;
        self.is_next_line(cond.span.hi(), body.span.lo(), at.indent, "")
            .or_else(|| {
                let start = BytePos(body.span.lo().0.checked_sub(at.indent as u32 + 1)?);
                self.line.is(cond.span.hi(), start, " =>")?;
                self.is_next_line(start, body.span.lo(), at.indent, "")
            })?;
        let pat_len = (pat.hi() - pat.lo()).to_usize();
        let cond_len = (cond.span.hi() - cond.span.lo()).to_usize();
        // 4 = ` if `, 5 = ` => {`
        let is_too_long = at.indent + pat_len + 4 + cond_len + 5 > self.line.config.max_width();
        if !is_too_long
            || pat_len <= self.line.config.tab_spaces()
            || single_expr(block).is_some()
            || !body.attrs.is_empty()
        {
            return None;
        }
        let need = self.line.pat(&arm.pat)?;
        self.fits(pat, need, at.indent, at, 5)?;
        let need = self.line.expr(cond)?;
        self.fits(cond.span, need, inner.indent + 3, inner, 5)?;
        self.block(block, body.span.lo(), at)?;
        Some(body.span.hi())
    }

    /// Gives the end with the comma.
    fn arm_body(&mut self, body: &Expr, column: usize, at: At) -> Option<BytePos> {
        let end = body.span.hi();
        if !body.attrs.is_empty() {
            return None;
        }
        if let ExprKind::Block(block, None) = &body.kind
            && matches!(block.rules, BlockCheckMode::Default)
        {
            if self.line.text(body.span.lo(), end) == b"{}" {
                return Some(end);
            }
            if let Some(expr) = single_expr(block) {
                self.needs_braces(expr, column)?;
            }
            self.block(block, body.span.lo(), at)?;
            return Some(end);
        }
        self.line.is(end, end + BytePos(1), ",")?;
        let reserved = 1 + usize::from(is_jump(body));
        if self.is_one_line(body.span) {
            self.expr(body, column, at, reserved)?;
        } else {
            can_flatten_block_around_this(body).then_some(())?;
            self.value(body, column, at, reserved)?;
        }
        Some(end + BytePos(1))
    }

    /// Whether the braces around the only expression of a match arm stay.
    fn needs_braces(&self, expr: &Expr, column: usize) -> Option<()> {
        let is_one_line = self.is_one_line(expr.span);
        let needs_them = match &expr.kind {
            _ if !expr.attrs.is_empty() || is_jump(expr) => false,
            ExprKind::MacCall(_) => true,
            ExprKind::If(..) | ExprKind::ForLoop(_) | ExprKind::While(..) => !is_one_line,
            _ => {
                let len = (expr.span.hi() - expr.span.lo()).to_usize();
                is_one_line && column + len + 1 > self.line.config.max_width()
            }
        };
        needs_them.then_some(())
    }

    /// With one field per line.
    fn struct_literal(
        &mut self,
        literal: &ast::StructExpr,
        span: Span,
        column: usize,
        at: At,
    ) -> Option<()> {
        if literal.qself.is_some() || !matches!(literal.rest, StructRest::None) {
            return None;
        }
        let path = literal.path.span;
        let need = self.line.path(&literal.path, true)?;
        self.fits(path, need, column, at, 4)?;
        let mut end = path.hi() + BytePos(2);
        self.line.is(path.hi(), end, " {")?;
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        let mut gap = Gap::First;
        let mut width = 0;
        let mut is_vertical = false;
        for field in &literal.fields {
            if !field.attrs.is_empty() {
                return None;
            }
            self.is_line_break(end, field.span.lo(), inner.indent, gap)?;
            end = field.span.hi() + BytePos(1);
            self.line.is(field.span.hi(), end, ",")?;
            if field.is_shorthand {
                self.fits(field.span, NO_NEED, inner.indent, inner, 1)?;
            } else {
                let (name, value) = (field.ident.span, field.expr.span);
                let could_be_shorter = self.line.config.use_field_init_shorthand()
                    && self.line.text(name.lo(), name.hi())
                        == self.line.text(value.lo(), value.hi());
                if could_be_shorter {
                    return None;
                }
                self.line.is(name.hi(), value.lo(), ": ")?;
                let offset = (value.lo() - name.lo()).to_usize();
                self.expr(&field.expr, inner.indent + offset, inner, 1)?;
            }
            width += (field.span.hi() - field.span.lo()).to_usize() + 2;
            is_vertical |= !self.is_one_line(field.span);
            gap = Gap::List;
        }
        is_vertical |= width > self.line.config.struct_lit_width() + 2;
        if !is_vertical {
            return None;
        }
        self.is_next_line(end, span.hi(), at.indent, "}")
    }

    /// The arguments of a call, with the parentheses from `lo` to `hi`. What is called takes
    /// `callee_len` columns from `column` on.
    fn args(
        &mut self,
        args: &[Box<Expr>],
        lo: BytePos,
        hi: BytePos,
        column: usize,
        callee_len: usize,
        at: At,
        reserved: usize,
    ) -> Option<()> {
        let context = self.line.context;
        let start = lo + BytePos(1);
        self.line.is(lo, start, "(")?;
        let (last, others) = args.split_last()?;
        if self.line.text(start, start + BytePos(1)) == b"\n" {
            return self.args_on_lines(args, start, hi, callee_len, at);
        }
        // The last argument starts on the line of the others.
        if !can_be_overflowed_expr(context, last, args.len()) || args_have_closure(others) {
            return None;
        }
        self.line.is(last.span.hi(), hi, ")")?;
        let mut end = start;
        for arg in others {
            self.line.is(end, arg.span.lo(), "")?;
            end = arg.span.hi() + BytePos(2);
            self.line.is(arg.span.hi(), end, ", ")?;
            let need = self.line.expr(arg)?;
            // Like in `args_on_lines`.
            let inner_need = self.line.indented(arg.span.hi() - arg.span.lo(), need);
            let offset = (arg.span.lo() - lo).to_usize();
            self.fits(
                arg.span,
                need.and(inner_need),
                column + callee_len + offset,
                at,
                2,
            )?;
        }
        (end == last.span.lo()).then_some(())?;
        let text = self.line.text(start, last.span.hi());
        let first_len = memchr::memchr(b'\n', text)?;
        let max_width = self.line.config.max_width().checked_sub(at.deeper)?;
        // 6 = what is reserved after the parameters of closures, and the parentheses
        let does_fit = first_len + 6 <= self.line.config.fn_call_width()
            && column + callee_len + first_len + reserved + 6 <= max_width;
        does_fit.then_some(())?;
        let offset = (last.span.lo() - lo).to_usize();
        let column = column + callee_len + offset;
        match &last.kind {
            ExprKind::Closure(closure) => {
                // Where it could be instead, on a line of its own.
                let least_column = match at.deeper {
                    0 => column,
                    _ => at.indent + callee_len + offset,
                };
                self.closure(closure, last.span, column, least_column, at)
            }
            ExprKind::Match(..) | ExprKind::Struct(_) if args.len() == 1 => {
                self.expr(last, column, at, reserved + 1)
            }
            _ => None,
        }
    }

    /// Each argument on a line of its own.
    fn args_on_lines(
        &mut self,
        args: &[Box<Expr>],
        start: BytePos,
        hi: BytePos,
        callee_len: usize,
        at: At,
    ) -> Option<()> {
        let context = self.line.context;
        let last = args.last()?;
        let is_combined = args.len() == 1 && callee_len < self.line.config.tab_spaces();
        if is_combined
            || can_be_overflowed_expr(context, last, args.len())
            || args_have_closure(args)
        {
            return None;
        }
        let max_short_len = self.line.config.short_array_element_width_threshold();
        let is_short = |arg: &Expr| {
            is_simple_expr(arg) && (arg.span.hi() - arg.span.lo()).to_usize() <= max_short_len
        };
        let inner = At {
            indent: at.indent + self.line.config.tab_spaces(),
            ..at
        };
        let mut end = start;
        let mut gap = Gap::First;
        let mut width = 0;
        let mut has_multi_line = false;
        for arg in args {
            self.is_line_break(end, arg.span.lo(), inner.indent, gap)?;
            end = arg.span.hi() + BytePos(1);
            self.line.is(arg.span.hi(), end, ",")?;
            self.expr(arg, inner.indent, inner, 1)?;
            has_multi_line |= !self.is_one_line(arg.span);
            width += (arg.span.hi() - arg.span.lo()).to_usize() + 2;
            gap = Gap::Args;
        }
        width -= 2;
        let is_too_wide = args.len() > 1 && width > self.line.config.fn_call_width()
            || at.indent + callee_len + 2 + width > self.line.config.max_width();
        if !(is_too_wide || has_multi_line && args.len() > 1)
            || args.iter().all(|arg| is_simple_expr(arg)) && args.iter().all(|arg| is_short(arg))
        {
            return None;
        }
        self.is_next_line(end, hi, at.indent, ")")
    }

    /// `|..| {` with statements in it.
    fn closure(
        &mut self,
        closure: &ast::Closure,
        span: Span,
        column: usize,
        least_column: usize,
        at: At,
    ) -> Option<()> {
        let is_plain = matches!(closure.binder, ClosureBinder::NotPresent)
            && closure.constness == ast::Const::No
            && closure.coroutine_marker.is_none()
            && closure.movability == Movability::Movable
            && matches!(closure.fn_decl.output, FnRetTy::Default(_));
        if !is_plain || !closure.body.attrs.is_empty() {
            return None;
        }
        let prefix = match closure.capture_clause {
            CaptureBy::Ref => "|",
            CaptureBy::Value { .. } => "move |",
            CaptureBy::Use { .. } => return None,
        };
        let start = span.lo() + BytePos(prefix.len() as u32);
        self.line.is(span.lo(), start, prefix)?;
        let body_lo = closure.body.span.lo();
        // 2 = `| `
        let end = BytePos(body_lo.0.checked_sub(2)?);
        self.line.is(end, body_lo, "| ")?;
        let need = self.line.params(&closure.fn_decl.inputs, start, end)?;
        self.fits(Span::new(span.lo(), body_lo), need, column, at, 5)?;
        let head_len = (body_lo - span.lo()).to_usize();
        match &closure.body.kind {
            ExprKind::Block(block, None) => {
                if let Some(expr) = single_expr(block) {
                    self.stays_in_closure_block(expr, least_column + head_len)?;
                }
                self.block(block, body_lo, at)
            }
            // With more indentation it could get braces.
            ExprKind::Match(..) if at.deeper == 0 => {
                self.expr(&closure.body, column + head_len, at, 1)
            }
            _ => None,
        }
    }

    /// Whether the braces around the only expression of a closure stay.
    fn stays_in_closure_block(&self, expr: &Expr, column: usize) -> Option<()> {
        let is_one_line = self.is_one_line(expr.span);
        let len = (expr.span.hi() - expr.span.lo()).to_usize();
        let stays = match &expr.kind {
            _ if !expr.attrs.is_empty() || is_jump(expr) => false,
            ExprKind::If(..) | ExprKind::ForLoop(_) | ExprKind::While(..) => {
                !is_one_line && self.is_not_joined(expr).is_some()
            }
            ExprKind::Call(..) | ExprKind::MethodCall(_) | ExprKind::Binary(..) => {
                !is_one_line || column + len > self.line.config.max_width()
            }
            _ => false,
        };
        stays.then_some(())
    }

    /// Method calls on one line up to the arguments of the last one.
    fn chain(&mut self, expr: &Expr, column: usize, at: At, reserved: usize) -> Option<()> {
        let hi = expr.span.hi();
        let mut last = expr;
        while let ExprKind::Try(inner) = &last.kind {
            self.line.is(inner.span.hi(), last.span.hi(), "?")?;
            last = inner;
        }
        let tries = (hi - last.span.hi()).to_usize();
        if let Some(receiver) = receiver(last)
            && last.attrs.is_empty()
            && (!self.is_one_line(receiver.span)
                || self
                    .line
                    .text(receiver.span.hi(), receiver.span.hi() + BytePos(1))
                    == b"\n")
        {
            return self.chain_on_lines(expr, column, at, reserved);
        }
        let ExprKind::MethodCall(call) = &last.kind else {
            if tries > 0 && matches!(last.kind, ExprKind::Call(..)) && last.attrs.is_empty() {
                return self.expr(last, column, at, reserved + 3 * tries);
            }
            return None;
        };
        let receiver = &call.receiver;
        if !receiver.attrs.is_empty() || !self.is_one_line(receiver.span) {
            return None;
        }
        let name = call.seg.ident.span;
        self.line.is(receiver.span.hi(), name.lo(), ".")?;
        let mut need = self.line.expr(receiver)?;
        need = need.and(
            self.line
                .indented(receiver.span.hi() - receiver.span.lo(), need),
        );
        let args_lo = match call.seg.args.as_deref() {
            Some(args) => {
                need = need.and(self.line.generic_args(args, name.hi(), true)?);
                args.span().hi()
            }
            None => name.hi(),
        };
        let lo = expr.span.lo();
        self.fits(
            Span::new(lo, args_lo),
            need,
            column,
            at,
            reserved + 3 * tries + 3,
        )?;
        let text = self.line.text(lo, last.span.hi());
        let first_len = memchr::memchr(b'\n', text)?;
        let is_receiver_root = !matches!(
            receiver.kind,
            ExprKind::MethodCall(_) | ExprKind::Field(..) | ExprKind::Await(..) | ExprKind::Try(_)
        );
        if !is_receiver_root && first_len + 2 * tries > self.line.config.chain_width() {
            return None;
        }
        if matches!(receiver.kind, ExprKind::Closure(_) | ExprKind::Range(..)) {
            return None;
        }
        if self.line.text(lo, receiver.span.hi()).ends_with(b".") {
            return None;
        }
        // With fewer lines the call is also laid out on a line of its own.
        let line_count = memchr::memchr_iter(b'\n', text).count() + 1;
        let deeper = if line_count < 5 {
            at.deeper + self.line.config.tab_spaces()
        } else {
            at.deeper
        };
        self.args(
            &call.args,
            args_lo,
            last.span.hi(),
            column + (receiver.span.hi() - lo).to_usize(),
            (args_lo - receiver.span.hi()).to_usize(),
            At { deeper, ..at },
            reserved + 3 * tries,
        )
    }

    /// Every link on a line of its own.
    fn chain_on_lines(
        &mut self,
        expr: &Expr,
        column: usize,
        at: At,
        reserved: usize,
    ) -> Option<()> {
        // The links with the `?` after them.
        let mut links = Vec::new();
        let mut root = expr;
        let mut end = expr.span.hi();
        loop {
            if !root.attrs.is_empty() {
                return None;
            }
            if let ExprKind::Try(inner) = &root.kind {
                self.line.is(inner.span.hi(), root.span.hi(), "?")?;
                root = inner;
            } else if let Some(receiver) = receiver(root) {
                links.push((root, end));
                root = receiver;
                end = receiver.span.hi();
            } else {
                break;
            }
        }
        links.reverse();
        let config = self.line.config;
        let max_width = config.max_width();
        let root_span = Span::new(expr.span.lo(), end);
        let root_len = (root_span.hi() - root_span.lo()).to_usize();
        let is_simple_root = matches!(
            root.kind,
            ExprKind::Path(..)
                | ExprKind::Call(..)
                | ExprKind::MacCall(_)
                | ExprKind::Paren(_)
                | ExprKind::Index(..)
        );
        // Shorter ones would get the first link on their line.
        let offset = if at.deeper > 0 { 0 } else { column - at.indent };
        let is_long_root = root_len + offset > config.tab_spaces();
        if !is_simple_root || !is_long_root || !self.is_one_line(root_span) {
            return None;
        }
        let tries = (end - root.span.hi()).to_usize();
        let need = self.line.expr(root)?;
        // What follows the chain counts for each of its lines.
        self.fits(root_span, need, column, at, reserved + 2 * tries)?;

        let inner = At {
            indent: at.indent + config.tab_spaces(),
            ..at
        };
        let (count, mut len) = (links.len(), root_len);
        let mut is_vertical = false;
        for (i, (link, link_end)) in links.into_iter().enumerate() {
            let is_last = i + 1 == count;
            let dot = end + BytePos(1 + inner.indent as u32);
            self.is_next_line(end, dot, inner.indent, "")?;
            let tries = (link_end - link.span.hi()).to_usize();
            let reserved = reserved + 2 * tries;
            let span = Span::new(dot, link_end);
            let name_start = dot + BytePos(1);
            let is_one_line = self.is_one_line(span);
            let mut need = NO_NEED;
            let mut first_len = (link_end - dot).to_usize();
            match &link.kind {
                ExprKind::Field(_, field) => {
                    if field.as_str().as_bytes()[0].is_ascii_digit() {
                        return None;
                    }
                    self.line.is(dot, field.span.lo(), ".")?;
                }
                ExprKind::Await(..) => self.line.is(dot, link.span.hi(), ".await")?,
                ExprKind::MethodCall(call) => {
                    let name = call.seg.ident.span;
                    self.line.is(dot, name_start, ".")?;
                    (name.lo() == name_start).then_some(())?;
                    let args_lo = match call.seg.args.as_deref() {
                        Some(args) => {
                            need = self.line.generic_args(args, name.hi(), true)?;
                            args.span().hi()
                        }
                        None => name.hi(),
                    };
                    let name_len = (args_lo - dot).to_usize();
                    if is_one_line {
                        need = need.and(self.line.args(&call.args, args_lo, link.span.hi())?);
                        if is_last
                            && !is_vertical
                            && call.args.len() > 1
                            && !(count > 1 && len + name_len >= config.chain_width())
                        {
                            return None;
                        }
                    } else {
                        let head = Span::new(dot, args_lo);
                        self.fits(head, need, inner.indent, inner, reserved + 2)?;
                        self.args(
                            &call.args,
                            args_lo,
                            link.span.hi(),
                            inner.indent,
                            name_len,
                            inner,
                            reserved + tries,
                        )?;
                        first_len = memchr::memchr(b'\n', self.line.text(dot, link_end))?;
                    }
                }
                _ => return None,
            }
            if is_one_line {
                self.fits(span, need, inner.indent, inner, reserved)?;
            }
            len += first_len;
            is_vertical |= !is_one_line && !is_last;
            end = link_end;
        }
        let limit = max_width - at.indent.min(max_width);
        is_vertical |= len > limit || count > 1 && len > config.chain_width();
        is_vertical.then_some(())
    }
}

fn is_spaces(text: &[u8], count: usize) -> Option<()> {
    (text.len() == count && text.iter().all(|b| *b == b' ')).then_some(())
}

fn is_jump(expr: &Expr) -> bool {
    matches!(
        expr.kind,
        ExprKind::Ret(_) | ExprKind::Break(..) | ExprKind::Continue(_)
    )
}

/// The only thing in the block.
fn single_expr(block: &Block) -> Option<&Expr> {
    match &block.stmts[..] {
        [
            ast::Stmt {
                kind: StmtKind::Expr(expr),
                ..
            },
        ] => Some(expr),
        _ => None,
    }
}

/// What a link of a chain is applied to.
fn receiver(expr: &Expr) -> Option<&Expr> {
    match &expr.kind {
        ExprKind::MethodCall(call) => Some(&call.receiver),
        ExprKind::Field(receiver, _) | ExprKind::Await(receiver, _) => Some(receiver),
        _ => None,
    }
}

/// Where a line break is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    /// After what opens the lines.
    First,
    Stmt,
    /// Between match arms or fields.
    List,
    Args,
}
