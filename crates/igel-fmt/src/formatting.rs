//! Formatting of one file, or of a piece of code inside a macro or comment.

use std::borrow::Cow;
use std::cell::{Cell, RefCell, RefMut};
use std::cmp::min;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Once;

use memchr::memchr;

use crate::comment::LineClasses;
use crate::config::{Config, NewlineStyle};
use crate::flat::lines::Complicated;
use crate::keep::keep_item_at;
use crate::layouts::Layouts;
use crate::macro_args::ParsedMacroArgs;
use crate::macros::parse_args_of;
use crate::rewrite::RewriteContext;
use crate::shape::Indent;
use crate::skip::SkipContext;
use crate::source_map::SnippetProvider;
use crate::syntax::SyntaxError;
use crate::syntax::ast;
use crate::syntax::lexer::{lex, lex_until_error};
use crate::syntax::parser::Parser;
use crate::syntax::span::{BytePos, Span};
use crate::syntax::stream::TokenBuf;
use crate::utils::{contains_skip, indent_next_line};
use crate::verify::{Change, verify};
use crate::visitor::FmtVisitor;

/// What the layout code noticed, apart from its output.
#[derive(Clone, Default)]
pub(crate) struct FormatReport(Rc<Findings>);

#[derive(Default)]
struct Findings {
    layouts: Rc<Layouts>,
    /// Of the macro calls by where their arguments start.
    macro_args: RefCell<HashMap<BytePos, Option<Rc<ParsedMacroArgs>>>>,
    complicated: RefCell<Complicated>,
    /// Grows with everything that happens apart from the output.
    effects: Cell<usize>,
    lost_comment: Cell<bool>,
    warnings: RefCell<Vec<(usize, Warning)>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Warning {
    DeprecatedAttr,
    BadAttr,
    /// An item stays as it is, as its layout would do this.
    Kept(&'static str),
}

impl std::fmt::Display for Warning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Warning::DeprecatedAttr => {
                f.write_str("`rustfmt_skip` is deprecated; use `rustfmt::skip`")
            }
            Warning::BadAttr => f.write_str("invalid attribute"),
            Warning::Kept(what) => write!(f, "left as it is: formatting would {what}"),
        }
    }
}

impl FormatReport {
    fn new(layouts: Rc<Layouts>) -> FormatReport {
        FormatReport(Rc::new(Findings {
            layouts,
            ..Findings::default()
        }))
    }

    pub(crate) fn layouts(&self) -> &Layouts {
        &self.0.layouts
    }

    /// The parsed arguments of a macro call.
    pub(crate) fn macro_args(
        &self,
        context: &RewriteContext<'_>,
        mac: &ast::MacCall,
    ) -> Option<Rc<ParsedMacroArgs>> {
        let start = mac.args.dspan.open.lo();
        if let Some(args) = self.0.macro_args.borrow().get(&start) {
            return args.clone();
        }
        let args = parse_args_of(context, mac).map(Rc::new);
        self.0.macro_args.borrow_mut().insert(start, args.clone());
        args
    }

    pub(crate) fn complicated(&self) -> RefMut<'_, Complicated> {
        self.0.complicated.borrow_mut()
    }

    pub(crate) fn effects(&self) -> usize {
        self.0.effects.get()
    }

    /// Something other than the output changed, so that this layout can't be used again.
    pub(crate) fn note_effect(&self) {
        self.0.effects.set(self.0.effects.get() + 1);
    }

    pub(crate) fn warn(&self, source: &SnippetProvider, span: Span, warning: Warning) {
        self.note_effect();
        let line = source.line_of_byte_pos(span.lo());
        self.0.warnings.borrow_mut().push((line, warning));
    }

    /// A piece of code was left as it is, because a comment in it has no place in the layout.
    pub(crate) fn lost_comment(&self) {
        self.note_effect();
        self.0.lost_comment.set(true);
    }
}

/// The text of a file, parsed.
pub(crate) struct ParsedFile {
    pub(crate) source: SnippetProvider,
    pub(crate) krate: ast::Crate,
    tokens: Rc<TokenBuf>,
}

impl ParsedFile {
    pub(crate) fn new(text: Rc<str>, config: &Config) -> Result<ParsedFile, SyntaxError> {
        ParsedFile::of_tokens(Rc::new(lex(text, config.edition())?))
    }

    fn of_tokens(tokens: Rc<TokenBuf>) -> Result<ParsedFile, SyntaxError> {
        Ok(ParsedFile {
            krate: Parser::new(tokens.clone()).parse_crate()?,
            source: SnippetProvider::new(tokens.src.clone()),
            tokens,
        })
    }
}

/// Formatted code, with `\n` at the end of lines.
pub(crate) struct Layout {
    pub(crate) text: String,
    pub(crate) warnings: Vec<(usize, Warning)>,
    /// Lines of the output that were left as they are.
    skipped: Vec<(usize, usize)>,
    macro_failure: bool,
    lost_comment: bool,
}

pub(crate) fn lay_out(
    file: &ParsedFile,
    config: &Config,
    skip: &SkipContext,
    is_macro_def: bool,
    layouts: &Rc<Layouts>,
) -> Layout {
    if config.disable_all_formatting() || contains_skip(&file.krate.attrs) {
        return Layout {
            text: file.source.entire_snippet().to_string(),
            warnings: Vec::new(),
            skipped: Vec::new(),
            macro_failure: false,
            lost_comment: false,
        };
    }
    let report = FormatReport::new(layouts.clone());
    let mut visitor = FmtVisitor::new(config, &file.source, report.clone());
    let source_len = file.source.entire_snippet().len();
    visitor.buffer.reserve(source_len + source_len / 8);
    visitor.skip_context.update(skip.clone());
    visitor.is_macro_def = is_macro_def;
    visitor.last_pos = BytePos(0);
    visitor.skip_empty_lines(file.source.end_pos());
    visitor.format_file(&file.krate, file.source.end_pos());

    let mut text = std::mem::take(&mut visitor.buffer);
    text.truncate(text.trim_end_matches('\n').len());
    text.push('\n');
    Layout {
        text,
        warnings: report.0.warnings.take(),
        skipped: visitor.skipped_range.take(),
        macro_failure: visitor.macro_rewrite_failure,
        lost_comment: report.0.lost_comment.get(),
    }
}

/// A formatted file.
#[derive(Debug)]
pub struct Formatted {
    pub text: String,
    /// With the line of the input.
    pub warnings: Vec<(usize, Warning)>,
}

#[derive(Debug)]
pub enum FormatError {
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
    /// The layout code failed; the file has to stay as it is.
    Internal(String),
    /// The output would not be the same code, or miss a comment.
    Altered {
        line: Option<usize>,
        what: &'static str,
    },
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::Syntax {
                line,
                column,
                message,
            } => write!(f, "{line}:{column}: {message}"),
            FormatError::Internal(message) => write!(f, "cannot be formatted: {message}"),
            FormatError::Altered { line, what } => {
                write!(f, "left as it is: formatting would {what}")?;
                match line {
                    Some(line) => write!(f, " in line {line}"),
                    None => Ok(()),
                }
            }
        }
    }
}

impl std::error::Error for FormatError {}

/// Formats the text of a file.
pub fn format_text(text: &str, config: &Config) -> Result<Formatted, FormatError> {
    if config.disable_all_formatting() {
        return Ok(Formatted {
            text: text.to_string(),
            warnings: Vec::new(),
        });
    }
    let file = parse_text(text, config)?;
    let mut skip = SkipContext::default();
    skip.update_with_attrs(&file.krate.attrs);
    format_parsed(text, file, config, &skip)
}

pub(crate) fn parse_text(text: &str, config: &Config) -> Result<ParsedFile, FormatError> {
    let source: Rc<str> = normalize(text).into();
    ParsedFile::new(source.clone(), config).map_err(|e| {
        let at = e.span.lo().to_usize().min(source.len());
        let before = source.get(..at).unwrap_or("");
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        FormatError::Syntax {
            line: before.matches('\n').count() + 1,
            column: before[line_start..].chars().count() + 1,
            message: e.message,
        }
    })
}

/// Layouts of a file, each with more items left as they are, before giving up on it.
const MAX_ROUNDS: usize = 20;

/// Layouts of a file, each of the one before, until nothing changes any more.
const MAX_PASSES: usize = 5;

/// Formats a file that was parsed from `text`. The result stays the same when it is formatted
/// again: a few layouts depend on where line breaks were, so changed text goes through once more.
pub(crate) fn format_parsed(
    text: &str,
    file: ParsedFile,
    config: &Config,
    skip: &SkipContext,
) -> Result<Formatted, FormatError> {
    let layouts = Rc::default();
    let (mut formatted, mut tokens) = format_once(text, file, config, skip, &layouts)?;
    if formatted.text == text {
        return Ok(formatted);
    }
    for _ in 1..MAX_PASSES {
        let invalid = |()| FormatError::Altered {
            line: None,
            what: "result in invalid code",
        };
        let known = tokens.filter(|tokens| *tokens.src == *formatted.text);
        let file = match known {
            Some(tokens) => ParsedFile::of_tokens(tokens).map_err(|_| invalid(()))?,
            None => parse_text(&formatted.text, config).map_err(|_| invalid(()))?,
        };
        let (again, new_tokens) = format_once(&formatted.text, file, config, skip, &layouts)?;
        if again.text == formatted.text {
            break;
        }
        formatted.text = again.text;
        tokens = new_tokens;
    }
    Ok(formatted)
}

/// The tokens are those of the output, if it is not the input.
fn format_once(
    text: &str,
    mut file: ParsedFile,
    config: &Config,
    skip: &SkipContext,
    layouts: &Rc<Layouts>,
) -> Result<(Formatted, Option<Rc<TokenBuf>>), FormatError> {
    let source = file.source.entire_snippet().clone();
    let mut kept = Vec::new();
    let mut rounds = 0;
    loop {
        STEPS_LEFT.set(2_000_000 + 50 * text.len());
        let (layout, change, tokens) = catch_quietly(|| {
            let layout = lay_out(&file, config, skip, false, layouts);
            if *layout.text == *source {
                return (layout, None, None);
            }
            let (tokens, error) = lex_until_error(layout.text.as_str().into(), config.edition());
            let change = verify(&file.tokens, &tokens, error.as_ref(), config).err();
            (layout, change, Some(Rc::new(tokens)))
        })
        .map_err(|panic| FormatError::Internal(panic_message(&*panic)))?;
        let is_unchanged = tokens.is_none();
        if let Some(change) = change {
            let (places, what) = match change {
                Change::Code(at) => (vec![at], "change the code"),
                Change::Comments(at) => (at, "lose or change a comment"),
                Change::Unreadable => (Vec::new(), "result in invalid code"),
            };
            let line = |at| file.source.line_of_byte_pos(at);
            let error = FormatError::Altered {
                line: places.first().map(|at| line(BytePos(*at))),
                what,
            };
            if rounds == MAX_ROUNDS {
                return Err(error);
            }
            rounds += 1;
            let count = kept.len();
            for at in places {
                // Several can be in one item.
                if kept[count..]
                    .last()
                    .is_some_and(|(span, _): &(Span, _)| at < span.hi().0)
                {
                    continue;
                }
                if let Some(item) = keep_item_at(&mut file.krate.items, BytePos(at)) {
                    kept.push((item, Warning::Kept(what)));
                }
            }
            if kept.len() == count {
                return Err(error);
            }
            layouts.clear();
            continue;
        }
        let mut warnings = layout.warnings;
        let line = |span: Span| file.source.line_of_byte_pos(span.lo());
        warnings.extend(kept.iter().map(|(span, warning)| (line(*span), *warning)));
        warnings.sort_by_key(|(line, _)| *line);
        let formatted = Formatted {
            text: if is_unchanged && config.newline_style() == NewlineStyle::Auto {
                text.to_string()
            } else {
                with_newlines(layout.text, text, config.newline_style())
            },
            warnings,
        };
        return Ok((formatted, tokens));
    }
}

/// Without byte order mark and carriage returns at the end of lines.
fn normalize(text: &str) -> Cow<'_, str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match memchr(b'\r', text.as_bytes()) {
        Some(_) => text.replace("\r\n", "\n").into(),
        None => text.into(),
    }
}

/// `formatted` with the ends of lines that `style` asks for. `Auto` takes those of the first
/// line of `original`.
fn with_newlines(formatted: String, original: &str, style: NewlineStyle) -> String {
    let is_windows = match style {
        NewlineStyle::Windows => true,
        NewlineStyle::Unix => false,
        NewlineStyle::Native => cfg!(windows),
        NewlineStyle::Auto => match original.find('\n') {
            Some(i) => original[..i].ends_with('\r'),
            None => cfg!(windows),
        },
    };
    if is_windows {
        formatted.replace('\n', "\r\n")
    } else {
        formatted
    }
}

thread_local! {
    static IS_CATCHING: Cell<bool> = const { Cell::new(false) };
    static STEPS_LEFT: Cell<usize> = const { Cell::new(0) };
}

/// Counts the layout of an expression. Several layouts are tried for each, which for closures and
/// calls in one another takes time exponential in their depth.
pub(crate) fn count_step(expr: Span) {
    let left = STEPS_LEFT.get();
    if left == 0 {
        panic!("expressions are nested too deeply");
    }
    let len = (expr.hi().0 - expr.lo().0) as usize;
    STEPS_LEFT.set(left.saturating_sub(1 + len / 64));
}

/// Like `catch_unwind`, without a message about the panic.
fn catch_quietly<T>(f: impl FnOnce() -> T) -> std::thread::Result<T> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !IS_CATCHING.get() || std::env::var_os("SHOW_PANICS").is_some() {
                previous(info);
            }
        }));
    });
    let was_catching = IS_CATCHING.replace(true);
    let result = catch_unwind(AssertUnwindSafe(f));
    IS_CATCHING.set(was_catching);
    result
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().map(|s| s.to_string());
    text.or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".into())
}

/// Code formatted on its own.
pub(crate) struct FormattedSnippet {
    pub(crate) snippet: String,
    non_formatted_ranges: Vec<(usize, usize)>,
}

impl FormattedSnippet {
    /// Whether line `n`, counted from 1, was left as it is.
    pub(crate) fn is_line_non_formatted(&self, n: usize) -> bool {
        self.non_formatted_ranges
            .iter()
            .any(|(low, high)| *low <= n && n <= *high)
    }
}

/// `None` if it cannot be formatted as a whole, in macro definitions also if a line with
/// whitespace at the end is left.
pub(crate) fn format_snippet(
    snippet: &str,
    config: &Config,
    is_macro_def: bool,
) -> Option<FormattedSnippet> {
    let layout = catch_unwind(AssertUnwindSafe(|| {
        let file = ParsedFile::new(snippet.into(), config).ok()?;
        let mut skip = SkipContext::default();
        skip.update_with_attrs(&file.krate.attrs);
        Some(lay_out(&file, config, &skip, is_macro_def, &Rc::default()))
    }));
    let layout = layout.ok()??;
    let unformatted = is_macro_def && (layout.lost_comment || has_trailing_whitespace(&layout));
    if layout.macro_failure || unformatted || layout.text.is_empty() && !snippet.is_empty() {
        return None;
    }
    Some(FormattedSnippet {
        snippet: layout.text,
        non_formatted_ranges: layout.skipped,
    })
}

fn has_trailing_whitespace(layout: &Layout) -> bool {
    let is_skipped = |n: usize| layout.skipped.iter().any(|(lo, hi)| *lo <= n && n <= *hi);
    let mut lines = layout.text.lines().enumerate();
    lines.any(|(i, line)| line.ends_with(char::is_whitespace) && !is_skipped(i + 1))
}

/// Formats statements by putting them into a function.
pub(crate) fn format_code_block(
    code_snippet: &str,
    config: &Config,
    is_macro_def: bool,
) -> Option<FormattedSnippet> {
    const FN_MAIN_PREFIX: &str = "fn main() {\n";

    let indent = Indent::from_width(config, config.tab_spaces());
    let mut snippet = String::with_capacity(code_snippet.len() * 2);
    snippet.push_str(FN_MAIN_PREFIX);
    let mut need_indent = true;
    for (kind, line) in LineClasses::new(code_snippet) {
        if need_indent {
            snippet.push_str(&indent.to_string(config));
        }
        snippet.push_str(&line);
        snippet.push('\n');
        need_indent = indent_next_line(kind, &line, config);
    }
    snippet.push('}');

    let mut result = String::with_capacity(snippet.len());
    let mut is_first = true;
    let mut formatted = format_snippet(&snippet, config, is_macro_def)?;
    for (low, high) in &mut formatted.non_formatted_ranges {
        *low -= 1;
        *high -= 1;
    }

    // Without the function around it, and with the lines one level to the left.
    let text = &formatted.snippet;
    let block_len = text.rfind('}').map_or(text.len(), |i| {
        text[..i]
            .strip_suffix(char::is_whitespace)
            .map_or(i, str::len)
    });
    let block_start = min(FN_MAIN_PREFIX.len(), block_len);
    let mut is_indented = true;
    let indent_str = indent.to_string(config);
    for (kind, ref line) in LineClasses::new(&text[block_start..block_len]) {
        if !is_first {
            result.push('\n');
        } else {
            is_first = false;
        }
        let trimmed_line = if !is_indented {
            line
        } else if line.len() > config.max_width() {
            // Either a comment or string that is too long, or something was not formatted.
            return None;
        } else {
            line.strip_prefix(indent_str.as_ref()).unwrap_or(line)
        };
        result.push_str(trimmed_line);
        is_indented = indent_next_line(kind, line, config);
    }
    Some(FormattedSnippet {
        snippet: result,
        non_formatted_ranges: formatted.non_formatted_ranges,
    })
}
