//! Checks that formatting has not changed the code.
//!
//! The tokens of input and output have to be the same in the same order, apart from what the
//! layout changes on purpose: separators at the end of lists, braces around the bodies of closures
//! and match arms, doubled parentheses and the like. Imports and other items that are sorted, and
//! comments, which can move, are compared without their order.

use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use memchr::memchr;

use crate::config::{Config, FloatLiteralTrailingZero, HexLiteralCase, ImportGranularity};
use crate::syntax::SyntaxError;
use crate::syntax::ast::AttrStyle;
use crate::syntax::span::Span;
use crate::syntax::stream::TokenBuf;
use crate::syntax::symbol::Edition;
use crate::syntax::token::{Token, TokenKind};

#[derive(Debug, PartialEq)]
pub(crate) enum Change {
    /// The code differs from this position of the input on.
    Code(u32),
    /// The comments there are missing in the output.
    Comments(Vec<u32>),
    /// The output is no Rust at all.
    Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Word<'a> {
    /// One character, also of longer operators: `> >` may become `>>`.
    Punct(u8),
    /// Identifier, literal or lifetime.
    Text(Cow<'a, str>),
    /// A doc comment for what follows.
    Doc(u64),
}

use Word::{Punct, Text};

/// The code of a file, prepared for the comparison.
struct Code<'a> {
    words: Vec<Word<'a>>,
    /// Where a word is in the source.
    at: Vec<u32>,
    /// The word closing the delimiter this one opens.
    closing: Vec<usize>,
    /// Items that are sorted, each as one text.
    sorted: Vec<(String, u32)>,
}

/// Compares the tokens of the input with those of the output, which end where it is no Rust.
pub(crate) fn verify(
    a: &TokenBuf,
    b: &TokenBuf,
    error: Option<&SyntaxError>,
    config: &Config,
) -> Result<(), Change> {
    let rewrites_comments = config.wrap_comments()
        || config.normalize_comments()
        || config.normalize_doc_attributes()
        || config.format_code_in_doc_comments();
    let ignores_order =
        config.reorder_impl_items() || config.condense_wildcard_suffixes() || rewrites_comments;
    if error.is_none() && !ignores_order && is_same_in_parts(a, b, config) {
        return Ok(());
    }
    let merges_imports = config.imports_granularity() != ImportGranularity::Preserve;
    let a_code = Code::new(a, &(0..a.tokens.len()), merges_imports);
    let b_code = Code::new(b, &(0..b.tokens.len()), merges_imports);
    if ignores_order {
        return same_words_in_any_order(&a_code, &b_code);
    }
    compare(&a_code, &b_code, config)?;
    if error.is_some() {
        return Err(Change::Unreadable);
    }
    if let Some(at) = differences(&a_code.sorted, &b_code.sorted).first() {
        return Err(Change::Code(*at));
    }
    let lost = differences(&sorted_comments(a), &sorted_comments(b));
    if lost.is_empty() {
        Ok(())
    } else {
        Err(Change::Comments(lost))
    }
}

fn compare(a: &Code<'_>, b: &Code<'_>, config: &Config) -> Result<(), Change> {
    Comparison {
        a,
        b,
        config,
        in_a: HashMap::new(),
        in_b: HashMap::new(),
    }
    .run()
}

/// Whether all that differs are pieces for which the slow comparison finds no change. It can also
/// miss that nothing changed.
fn is_same_in_parts(a: &TokenBuf, b: &TokenBuf, config: &Config) -> bool {
    let mut parts = Vec::new();
    different_parts(
        a,
        b,
        (0..a.tokens.len(), 0..b.tokens.len()),
        &mut parts,
    );
    let merges_imports = config.imports_granularity() != ImportGranularity::Preserve;
    let is_same = |(in_a, in_b): &(Range<usize>, Range<usize>)| {
        // What may be dropped or added can depend on what follows.
        let a = Code::new(a, &with_next(a, in_a), merges_imports);
        let b = Code::new(b, &with_next(b, in_b), merges_imports);
        compare(&a, &b, config).is_ok() && differences(&a.sorted, &b.sorted).is_empty()
    };
    parts.iter().all(is_same)
        && (has_same_comments(a, b)
            || differences(&sorted_comments(a), &sorted_comments(b)).is_empty())
}

fn with_next(tokens: &TokenBuf, range: &Range<usize>) -> Range<usize> {
    range.start..(range.end + 1).min(tokens.tokens.len())
}

fn has_same_comments(a: &TokenBuf, b: &TokenBuf) -> bool {
    let mut in_b = comments(b);
    comments(a).all(|(comment, _)| {
        in_b.next()
            .is_some_and(|(other, _)| is_same_comment(comment, other))
    }) && in_b.next().is_none()
}

/// Finds the statements, items and the like in the ranges that differ, inside of others where
/// only their bodies do.
fn different_parts(
    a: &TokenBuf,
    b: &TokenBuf,
    (in_a, in_b): (Range<usize>, Range<usize>),
    parts: &mut Vec<(Range<usize>, Range<usize>)>,
) {
    let (mut i, mut j) = (in_a.start, in_b.start);
    while i < in_a.end || j < in_b.end {
        let a_end = part_end(a, i, in_a.end);
        let b_end = part_end(b, j, in_b.end);
        if is_same_in_order(a, i..a_end, b, j..b_end) {
            (i, j) = (a_end, b_end);
            continue;
        }
        if let (Some(a_open), Some(b_open)) = (body_start(a, i, a_end), body_start(b, j, b_end))
            && is_same_in_order(a, i..a_open, b, j..b_open)
        {
            let bodies = (a_open + 1..a_end - 1, b_open + 1..b_end - 1);
            different_parts(a, b, bodies, parts);
            (i, j) = (a_end, b_end);
            continue;
        }
        let start = (i, j);
        (i, j) = next_same_part(a, a_end..in_a.end, b, b_end..in_b.end);
        parts.push((start.0..i, start.1..j));
    }
}

/// Where a statement, item, match arm or the like ends, or a part of one after `}`.
fn part_end(tokens: &TokenBuf, start: usize, end: usize) -> usize {
    let mut i = start;
    while i < end {
        let kind = tokens.tokens[i].kind;
        let close = tokens.closing[i] as usize;
        i = if close > i { close + 1 } else { i + 1 };
        if matches!(kind, TokenKind::Semi | TokenKind::Comma | TokenKind::OpenBrace) {
            break;
        }
    }
    i.min(end)
}

/// The `{` of the braces a part ends with.
fn body_start(tokens: &TokenBuf, start: usize, end: usize) -> Option<usize> {
    let mut i = start;
    while i < end {
        let close = tokens.closing[i] as usize;
        if close + 1 == end && tokens.tokens[i].kind == TokenKind::OpenBrace {
            return Some(i);
        }
        i = if close > i { close + 1 } else { i + 1 };
    }
    None
}

/// The nearest parts that are the same, or the ends.
fn next_same_part(
    a: &TokenBuf,
    in_a: Range<usize>,
    b: &TokenBuf,
    in_b: Range<usize>,
) -> (usize, usize) {
    const MAX_PARTS: usize = 8;
    let starts = |tokens: &TokenBuf, range: &Range<usize>| {
        let next = |start: &usize| Some(part_end(tokens, *start, range.end));
        std::iter::successors(Some(range.start), next)
            .take_while(|start| *start < range.end)
            .take(MAX_PARTS)
            .collect::<Vec<_>>()
    };
    let (a_starts, b_starts) = (starts(a, &in_a), starts(b, &in_b));
    for distance in 0..a_starts.len() + b_starts.len() {
        for (x, i) in a_starts.iter().enumerate().take(distance + 1) {
            let Some(j) = b_starts.get(distance - x) else {
                continue;
            };
            let a_end = part_end(a, *i, in_a.end);
            let b_end = part_end(b, *j, in_b.end);
            if is_same_in_order(a, *i..a_end, b, *j..b_end) {
                return (*i, *j);
            }
        }
    }
    (in_a.end, in_b.end)
}

/// A quick answer for the usual changes: only whitespace, and commas at the end of lists.
fn is_same_in_order(a: &TokenBuf, in_a: Range<usize>, b: &TokenBuf, in_b: Range<usize>) -> bool {
    let is_closed_by = |tokens: &TokenBuf, i: usize| {
        let next = tokens.tokens.get(i + 1);
        tokens.tokens[i].kind == TokenKind::Comma
            && next.is_some_and(|next| next.kind.close_delim().is_some())
    };
    let is_same = |a_token: Token, b_token: Token| {
        a_token.kind == b_token.kind
            && match a_token.kind {
                TokenKind::Literal(_) => a.text(a_token.span) == b.text(b_token.span),
                TokenKind::DocComment(..) => {
                    is_same_comment(a.text(a_token.span), b.text(b_token.span))
                }
                _ => true,
            }
    };
    let (mut i, mut j) = (in_a.start, in_b.start);
    loop {
        if i < in_a.end && j < in_b.end && is_same(a.tokens[i], b.tokens[j]) {
            i += 1;
            j += 1;
        } else if i < in_a.end && is_closed_by(a, i) {
            i += 1;
        } else if j < in_b.end && is_closed_by(b, j) {
            j += 1;
        } else {
            return i == in_a.end && j == in_b.end;
        }
    }
}

fn is_same_comment(a: &str, b: &str) -> bool {
    a == b || comment_content(a) == comment_content(b)
}

/// The contents of the comments, and where they are.
fn sorted_comments(tokens: &TokenBuf) -> Vec<(u64, u32)> {
    let mut contents: Vec<_> = comments(tokens)
        .map(|(text, at)| (comment_content(text), at as u32))
        .collect();
    contents.sort_unstable();
    contents
}

/// The comments between the tokens, and where they are.
fn comments(tokens: &TokenBuf) -> impl Iterator<Item = (&str, usize)> {
    let mut end = 0;
    let gaps = tokens.tokens.iter().map(move |token| {
        let start = end;
        let is_last = token.kind == TokenKind::Eof;
        let lo = if is_last {
            tokens.src.len()
        } else {
            token.span.lo().to_usize().max(start)
        };
        end = token.span.hi().to_usize().max(start);
        (start, lo)
    });
    gaps.filter(|(start, end)| end - start > 1)
        .flat_map(|(start, end)| comments_between(&tokens.src[..end], start))
}

/// The comments from `start` to the end of `text`.
fn comments_between(text: &str, mut start: usize) -> impl Iterator<Item = (&str, usize)> {
    std::iter::from_fn(move || {
        let at = start + memchr(b'/', &text.as_bytes()[start..])?;
        let rest = &text[at..];
        let len = if rest.starts_with("//") {
            memchr(b'\n', rest.as_bytes()).unwrap_or(rest.len())
        } else {
            block_comment_len(rest)
        };
        start = at + len;
        Some((&rest[..len], at))
    })
}

/// Where those of `a` are that `b` has not, or not as often. Both are sorted.
fn differences<T: Ord>(a: &[(T, u32)], b: &[(T, u32)]) -> Vec<u32> {
    let mut missing = Vec::new();
    let mut has_more = false;
    let mut b = b.iter().peekable();
    for (item, at) in a {
        while b.next_if(|(other, _)| other < item).is_some() {
            has_more = true;
        }
        if b.next_if(|(other, _)| other == item).is_none() {
            missing.push(*at);
        }
    }
    missing.sort_unstable();
    if missing.is_empty() && (has_more || b.next().is_some()) {
        missing.push(a.last().map_or(0, |(_, at)| *at));
    }
    missing
}

/// Weaker, for options that move code or change comments: every name and literal is still there.
fn same_words_in_any_order(a: &Code<'_>, b: &Code<'_>) -> Result<(), Change> {
    let count = |code: &Code<'_>| {
        let mut words: Vec<_> = code
            .words
            .iter()
            .filter(|w| match w {
                Punct(_) | Word::Doc(_) => false,
                // `#[doc = ".."]` can become a comment.
                Text(t) => !t.starts_with("doc") && !t.starts_with('"') && t != "_" && t != "in",
            })
            .map(hash)
            .collect();
        words.sort_unstable();
        words
    };
    if count(a) == count(b) {
        Ok(())
    } else {
        Err(Change::Code(0))
    }
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// The content of a comment without what depends on its layout.
fn comment_content(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for c in text.chars() {
        if !c.is_whitespace() && c != '*' && c != '/' {
            hash = (hash ^ u64::from(c)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            hash ^= hash >> 32;
        }
    }
    hash
}

impl<'a> Code<'a> {
    fn new(tokens: &'a TokenBuf, range: &Range<usize>, merges_imports: bool) -> Code<'a> {
        let mut code = Code {
            words: Vec::with_capacity(range.len() * 3 / 2),
            at: Vec::with_capacity(range.len() * 3 / 2),
            closing: Vec::new(),
            sorted: Vec::new(),
        };
        for token in &tokens.tokens[range.clone()] {
            code.add_token(token.kind, tokens.text(token.span), token.span);
        }

        code.find_closing();
        code.take_sorted_items(tokens.edition);
        if merges_imports {
            // `a` can become `a::{self, b}`.
            for (item, _) in &mut code.sorted {
                *item = item.replace("::self", "");
            }
        }
        code.sorted.sort_unstable();
        code.sorted.dedup_by(|a, b| a.0 == b.0);
        code.find_closing();
        code
    }

    fn add_token(&mut self, kind: TokenKind, text: &'a str, span: Span) {
        let word = match kind {
            TokenKind::Eof => return,
            TokenKind::DocComment(_, AttrStyle::Outer) => Word::Doc(comment_content(text)),
            TokenKind::DocComment(_, AttrStyle::Inner) => {
                Text(format!("doc {}", comment_content(text)).into())
            }
            // `x.0.1`, which can also be written `x.0 .1`.
            TokenKind::Literal(_)
                if text.contains('.')
                    && text.bytes().all(|b| b == b'.' || b.is_ascii_digit())
                    && self.ends_with_field_access() =>
            {
                for (i, field) in text.split('.').enumerate() {
                    if i > 0 {
                        self.words.push(Punct(b'.'));
                        self.at.push(span.lo().0);
                    }
                    if !field.is_empty() {
                        self.words.push(Text(field.into()));
                        self.at.push(span.lo().0);
                    }
                }
                return;
            }
            TokenKind::Ident(..) | TokenKind::Lifetime(..) | TokenKind::Literal(_) => {
                Text(text.into())
            }
            _ => {
                for (i, byte) in text.bytes().enumerate() {
                    self.words.push(Punct(byte));
                    self.at.push(span.lo().0 + i as u32);
                }
                return;
            }
        };
        self.words.push(word);
        self.at.push(span.lo().0);
    }

    fn ends_with_field_access(&self) -> bool {
        matches!(self.words[..], [.., ref before, Punct(b'.')] if *before != Punct(b'.'))
    }

    fn find_closing(&mut self) {
        self.closing = vec![0; self.words.len()];
        let mut open = Vec::new();
        for (i, word) in self.words.iter().enumerate() {
            match word {
                Punct(b'(' | b'[' | b'{') => open.push(i),
                Punct(b')' | b']' | b'}') => {
                    if let Some(start) = open.pop() {
                        self.closing[start] = i;
                    }
                }
                _ => {}
            }
        }
    }

    /// Moves imports, `extern crate` and `mod name;` with their attributes to `sorted`, and takes
    /// `derive`s apart, which can be merged.
    fn take_sorted_items(&mut self, edition: Edition) {
        let len = self.words.len();
        let words = std::mem::replace(&mut self.words, Vec::with_capacity(len));
        let at = std::mem::replace(&mut self.at, Vec::with_capacity(len));
        let mut i = 0;
        while i < words.len() {
            if let Some(end) = self.take_derive(&words, &at, i) {
                i = end;
                continue;
            }
            if let Text(text) = &words[i] {
                let items = match text.as_ref() {
                    "use" => use_items(&words, i + 1, edition),
                    "mod" => mod_item(&words, i + 1),
                    "extern" => extern_crate_item(&words, i + 1),
                    _ => None,
                };
                if let Some((items, end)) = items
                    && let Some(start) = self.item_start()
                {
                    let position = self.at.get(start).copied().unwrap_or(at[i]);
                    let prefix = join(&self.words[start..]);
                    self.words.truncate(start);
                    self.at.truncate(start);
                    let kind = &text;
                    let items = items.into_iter();
                    // `use a::{};` and `use self;` are left out of the output.
                    let items = items.filter(|item| !item.ends_with("{}") && item != "self");
                    self.sorted
                        .extend(items.map(|item| (format!("{prefix} {kind} {item}"), position)));
                    i = end;
                    continue;
                }
            }
            self.words.push(words[i].clone());
            self.at.push(at[i]);
            i += 1;
        }
    }

    /// `#[derive(A, B)]` as the words `A` and `B`.
    fn take_derive(&mut self, words: &[Word<'a>], at: &[u32], i: usize) -> Option<usize> {
        let is_derive = words[i] == Punct(b'#')
            && words.get(i + 1) == Some(&Punct(b'['))
            && matches!(words.get(i + 2), Some(Text(t)) if t == "derive")
            && words.get(i + 3) == Some(&Punct(b'('));
        if !is_derive {
            return None;
        }
        let close = self.closing[i + 3];
        if words.get(close + 1) != Some(&Punct(b']')) {
            return None;
        }
        for name in words[i + 4..close].split(|w| *w == Punct(b',')) {
            if !name.is_empty() {
                self.words
                    .push(Text(format!("derive {}", join(name)).into()));
                self.at.push(at[i]);
            }
        }
        Some(close + 2)
    }

    /// Where the attributes and the visibility before the current word start, if an item can
    /// start there.
    fn item_start(&self) -> Option<usize> {
        let words = &self.words;
        let open_of = |close: usize, open: u8| {
            let mut depth = 0;
            (0..=close)
                .rev()
                .find(|&i| {
                    match words[i] {
                        Punct(b')' | b']' | b'}') => depth += 1,
                        Punct(b'(' | b'[' | b'{') => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                })
                .filter(|&i| words[i] == Punct(open))
        };
        let is_text = |i: usize, text: &str| matches!(&words[i], Text(t) if t == text);
        let mut start = words.len();
        if start > 0 && words[start - 1] == Punct(b')') {
            let open = open_of(start - 1, b'(')?;
            if open > 0 && is_text(open - 1, "pub") {
                start = open - 1;
            }
        } else if start > 0 && (is_text(start - 1, "pub") || is_text(start - 1, "crate")) {
            start -= 1;
        }
        while start > 0 {
            match words[start - 1] {
                Word::Doc(_) => start -= 1,
                Punct(b']') => {
                    let open = open_of(start - 1, b'[')?;
                    if open == 0 || words[open - 1] != Punct(b'#') {
                        break;
                    }
                    start = open - 1;
                }
                _ => break,
            }
        }
        let can_start = match start.checked_sub(1).map(|i| &words[i]) {
            None => true,
            Some(Punct(b)) => matches!(b, b';' | b'{' | b'}' | b']' | b')' | b'(' | b'['),
            // Documentation of the file, or a `derive`.
            Some(Text(text)) => text.contains(' '),
            Some(Word::Doc(_)) => false,
        };
        can_start.then_some(start)
    }
}

/// The length of the block comment the text starts with.
pub(crate) fn block_comment_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"/*") {
            depth += 1;
            i += 2;
        } else if bytes[i..].starts_with(b"*/") {
            depth -= 1;
            i += 2;
            if depth == 0 {
                break;
            }
        } else {
            i += 1;
        }
    }
    i.max(1).min(bytes.len())
}

/// The words as one text, without separators at the end of lists.
fn join(words: &[Word<'_>]) -> String {
    let mut text = String::new();
    for (i, word) in words.iter().enumerate() {
        match word {
            Punct(b',') if matches!(words.get(i + 1), Some(Punct(b')' | b']' | b'}'))) => {}
            Punct(b) => text.push(*b as char),
            Text(t) if t == "in" => {}
            Text(t) => {
                text.push(' ');
                text.push_str(t);
            }
            Word::Doc(content) => text.push_str(&format!(" {content}")),
        }
    }
    text
}

type Items = (Vec<String>, usize);

/// The names a `use` brings in, and the word after its `;`.
fn use_items(words: &[Word<'_>], start: usize, edition: Edition) -> Option<Items> {
    let mut items = Vec::new();
    let mut end = start;
    use_tree(words, &mut end, String::new(), false, edition, &mut items)?;
    (words.get(end) == Some(&Punct(b';'))).then_some((items, end + 1))
}

fn use_tree(
    words: &[Word<'_>],
    i: &mut usize,
    mut path: String,
    is_in_list: bool,
    edition: Edition,
    items: &mut Vec<String>,
) -> Option<()> {
    loop {
        match words.get(*i)? {
            Punct(b':') => {
                // At the start only later editions distinguish it.
                if !path.is_empty() || edition >= Edition::Edition2018 {
                    path.push(':');
                }
            }
            Punct(b'$') => path.push('$'),
            Punct(b'*') => {
                *i += 1;
                items.push(path + "*");
                return Some(());
            }
            Punct(b'{') => {
                *i += 1;
                let mut is_empty = true;
                while words.get(*i)? != &Punct(b'}') {
                    is_empty = false;
                    use_tree(words, i, path.clone(), true, edition, items)?;
                    if words.get(*i)? == &Punct(b',') {
                        *i += 1;
                    } else if words.get(*i)? != &Punct(b'}') {
                        return None;
                    }
                }
                *i += 1;
                if is_empty {
                    items.push(path + "{}");
                }
                return Some(());
            }
            Text(t) if t == "as" => {
                let Text(alias) = words.get(*i + 1)? else {
                    return None;
                };
                *i += 2;
                let path = without_self(path, is_in_list);
                let is_same = path.rsplit(':').next() == Some(alias);
                items.push(if is_same { path } else { path + " as " + alias });
                return Some(());
            }
            Text(t) => path.push_str(t),
            _ => {
                if path.is_empty() {
                    return None;
                }
                items.push(without_self(path, is_in_list));
                return Some(());
            }
        }
        *i += 1;
    }
}

/// `use a::self;` becomes `use a;`.
fn without_self(path: String, is_in_list: bool) -> String {
    match path.strip_suffix("::self") {
        Some(module) if !is_in_list && !module.is_empty() => module.to_string(),
        _ => path,
    }
}

fn mod_item(words: &[Word<'_>], start: usize) -> Option<Items> {
    match (words.get(start)?, words.get(start + 1)?) {
        (Text(name), Punct(b';')) => Some((vec![name.to_string()], start + 2)),
        _ => None,
    }
}

fn extern_crate_item(words: &[Word<'_>], start: usize) -> Option<Items> {
    if !matches!(&words[start..], [Text(t), ..] if t == "crate") {
        return None;
    }
    let len = words[start..].iter().position(|w| *w == Punct(b';'))?;
    let end = start + len;
    Some((vec![join(&words[start..end])], end + 1))
}

/// What a closing delimiter stands for whose opening one was treated specially.
#[derive(Clone, Copy, PartialEq)]
enum Closing {
    Dropped,
    Becomes(u8),
}

struct Comparison<'c, 'a> {
    a: &'c Code<'a>,
    b: &'c Code<'a>,
    config: &'c Config,
    in_a: HashMap<usize, Closing>,
    in_b: HashMap<usize, Closing>,
}

impl Comparison<'_, '_> {
    fn run(mut self) -> Result<(), Change> {
        let (mut i, mut j) = (0, 0);
        loop {
            let (a, b) = (self.a.words.get(i), self.b.words.get(j));
            match self.in_a.get(&i) {
                Some(Closing::Dropped) => {
                    i += 1;
                    continue;
                }
                Some(Closing::Becomes(byte)) if b == Some(&Punct(*byte)) => {
                    i += 1;
                    j += 1;
                    continue;
                }
                _ => {}
            }
            if self.in_b.contains_key(&j) {
                j += 1;
                continue;
            }
            if let (Some(Punct(open @ (b'{' | b'('))), true) = (a, a == b) {
                let (in_a, in_b) = (open_run(&self.a.words, i), open_run(&self.b.words, j));
                // One of `((x).y())` in the input is not there, not the inner one.
                if in_a > in_b && *open == b'(' && is_doubled(self.a, i) {
                    self.in_a.insert(self.a.closing[i], Closing::Dropped);
                    i += 1;
                    continue;
                }
                // `|| { x }.y()` became `|| { { x }.y() }`.
                if in_a < in_b && *open == b'{' && is_body(&self.b.words, j) {
                    self.in_b.insert(self.b.closing[j], Closing::Dropped);
                    j += 1;
                    continue;
                }
            }
            match (a, b) {
                (None, None) => return Ok(()),
                (Some(a), Some(b)) if self.is_same(a, b) => {
                    i += 1;
                    j += 1;
                }
                _ => {
                    if let Some(count) = self.dropped(i, j) {
                        i += count;
                    } else if self.is_added(i, j) {
                        j += 1;
                    } else {
                        let at = self.a.at.get(i).or(self.a.at.last());
                        return Err(Change::Code(at.copied().unwrap_or(0)));
                    }
                }
            }
        }
    }

    fn is_same(&self, a: &Word<'_>, b: &Word<'_>) -> bool {
        if a == b {
            return true;
        }
        let config = self.config;
        match (a, b) {
            (Text(a), Text(b)) if a.starts_with(|c: char| c.is_ascii_digit()) => {
                let changes_zeros =
                    config.float_literal_trailing_zero() != FloatLiteralTrailingZero::Preserve;
                let changes_case = config.hex_literal_case() != HexLiteralCase::Preserve;
                (changes_case && a.eq_ignore_ascii_case(b))
                    || (changes_zeros && without_zeros(a) == without_zeros(b))
            }
            (Text(a), Text(b)) if config.format_strings() && a.starts_with('"') => {
                let content = |s: &str| {
                    let is_content = |c: &char| !c.is_whitespace() && *c != '\\';
                    s.chars().filter(is_content).collect::<String>()
                };
                content(a) == content(b)
            }
            // The indentation after a `\` at the end of a line is no part of the string.
            (Text(a), Text(b)) if a.contains("\\\n") && a.ends_with('"') => {
                let joined = |s: &str| {
                    let mut lines = s.split("\\\n");
                    let first = lines.next().unwrap_or("").to_string();
                    lines.fold(first, |text, line| text + "\\\n" + line.trim_start())
                };
                !a[..a.find('"').unwrap_or(0)].contains('r') && joined(a) == joined(b)
            }
            _ => false,
        }
    }

    /// How many words of the input, from `i` on, are left out of the output on purpose.
    fn dropped(&mut self, i: usize, j: usize) -> Option<usize> {
        let words = &self.a.words;
        let prev = i.checked_sub(1).map(|i| &words[i]);
        let next = words.get(i + 1);
        let is_text =
            |word: Option<&Word<'_>>, text: &str| matches!(word, Some(Text(t)) if t == text);
        match words.get(i)? {
            Punct(b',') => {
                let after_block = j > 0 && self.b.words[j - 1] == Punct(b'}');
                (ends_list(next) || after_block).then_some(1)
            }
            Punct(b';') => matches!(prev, None | Some(Punct(b';' | b'}' | b'{'))).then_some(1),
            Punct(b'|') => starts_pattern(prev).then_some(1),
            Punct(b'+') => (ends_list(next)).then_some(1),
            Punct(b'<') if next == Some(&Punct(b'>')) => Some(2),
            Text(t)
                if t == "for" && matches!(words.get(i + 1..i + 3)?, [Punct(b'<'), Punct(b'>')]) =>
            {
                Some(3)
            }
            // `<T:>` and `trait Name: {}`, but not `where 'a:,`.
            Punct(b':')
                if next == Some(&Punct(b'>'))
                    || matches!(next, Some(Punct(b',' | b'{')))
                        && !matches!(prev, Some(Text(t)) if t.starts_with('\'')) =>
            {
                Some(1)
            }
            // `A::<>::B`
            Punct(b':') if words.get(i + 1..i + 4)? == [Punct(b':'), Punct(b'<'), Punct(b'>')] => {
                Some(4)
            }
            // `pub(in ::path)`
            Punct(b':') if is_text(prev, "in") && next == Some(&Punct(b':')) => Some(2),
            // `Vec::<T>` in a type.
            Punct(b':')
                if next == Some(&Punct(b':'))
                    && matches!(words.get(i + 2), Some(Punct(b'<' | b'('))) =>
            {
                Some(2)
            }
            Punct(b'{') if is_body(words, i) => {
                self.in_a.insert(self.a.closing[i], Closing::Dropped);
                Some(1)
            }
            // `macro name { (..) => {..} }` becomes `macro name(..) {..}`.
            Punct(b'{') if is_text(i.checked_sub(2).map(|i| &words[i]), "macro") => {
                let arrow = self.a.closing[i + 1] + 1;
                let body_end = self.a.closing[arrow + 2];
                if words.get(arrow..arrow + 2)? != [Punct(b'='), Punct(b'>')] || body_end == 0 {
                    return None;
                }
                let semicolon = (words.get(body_end + 1)? == &Punct(b';')).then_some(body_end + 1);
                let dropped = [arrow, arrow + 1, self.a.closing[i]];
                let dropped = dropped.into_iter().chain(semicolon);
                self.in_a.extend(dropped.map(|i| (i, Closing::Dropped)));
                Some(1)
            }
            // `{ { x } }` as a body.
            Punct(b'{') if i > 0 && prev == Some(&Punct(b'{')) && is_doubled(self.a, i - 1) => {
                self.in_a.insert(self.a.closing[i], Closing::Dropped);
                Some(1)
            }
            // `=> (..)` in `macro_rules!`.
            Punct(b'(' | b'[')
                if self.b.words.get(j) == Some(&Punct(b'{'))
                    && i > 1
                    && prev == Some(&Punct(b'>'))
                    && words[i - 2] == Punct(b'=')
                    && open_run(words, i) == open_run(&self.b.words, j) =>
            {
                self.in_a.insert(self.a.closing[i], Closing::Becomes(b'}'));
                self.in_b.insert(j, Closing::Dropped);
                Some(1)
            }
            Punct(b'(') if prev == Some(&Punct(b'(')) => {
                self.in_a.insert(self.a.closing[i], Closing::Dropped);
                Some(1)
            }
            // `vec!(..)` becomes `vec![..]`.
            Punct(b'(' | b'{')
                if prev == Some(&Punct(b'!'))
                    && is_text(i.checked_sub(2).map(|i| &words[i]), "vec")
                    && self.b.words.get(j) == Some(&Punct(b'[')) =>
            {
                self.in_a.insert(self.a.closing[i], Closing::Becomes(b']'));
                self.in_b.insert(j, Closing::Dropped);
                Some(1)
            }
            Punct(b':')
                if self.config.use_field_init_shorthand() && prev.is_some() && prev == next =>
            {
                Some(2)
            }
            Text(t) if t == "where" => ends_list(next).then_some(1),
            Text(t) if t == "in" => is_text(next, "crate")
                .then_some(1)
                .or(is_text(next, "self").then_some(1))
                .or(is_text(next, "super").then_some(1)),
            Text(t) if t == "\"C\"" => is_text(prev, "extern").then_some(1),
            Text(t) if self.config.use_try_shorthand() && (t == "try" || t == "r#try") => {
                if next != Some(&Punct(b'!')) {
                    return None;
                }
                self.in_a
                    .insert(self.a.closing[i + 2], Closing::Becomes(b'?'));
                Some(3)
            }
            _ => None,
        }
    }

    /// Whether the word `j` of the output was added on purpose.
    fn is_added(&mut self, i: usize, j: usize) -> bool {
        let words = &self.b.words;
        let prev = j.checked_sub(1).map(|j| &words[j]);
        let next = words.get(j + 1);
        match words.get(j) {
            Some(Punct(b',')) => {
                let after_dropped_block = i > 0 && self.in_a.contains_key(&(i - 1));
                // Only a match arm can do without one.
                let after_block = prev == Some(&Punct(b'}'));
                ends_list(next) || after_dropped_block || after_block
            }
            Some(Punct(b';')) => {
                matches!(next, None | Some(Punct(b'}'))) || matches!(prev, Some(Punct(b')' | b']')))
            }
            Some(Punct(b'|')) => starts_pattern(prev),
            Some(Punct(b'{')) if is_body(words, j) => {
                self.in_b.insert(self.b.closing[j], Closing::Dropped);
                true
            }
            // `(|| 1..).method()` for `|| 1.. .method()`, and `(1.).method()`.
            Some(Punct(b'(')) => {
                let close = self.b.closing[j];
                let is_receiver = words.get(close + 1) == Some(&Punct(b'.'))
                    && match next {
                        Some(Punct(byte)) => *byte == b'|',
                        Some(Text(t)) => {
                            t.ends_with('.') || matches!(&**t, "move" | "static" | "async")
                        }
                        _ => false,
                    };
                if is_receiver {
                    self.in_b.insert(close, Closing::Dropped);
                }
                is_receiver
            }
            Some(Text(t)) if t == "\"C\"" => matches!(prev, Some(Text(t)) if t == "extern"),
            _ => false,
        }
    }
}

/// A number without zeros after the point and before the exponent or suffix.
fn without_zeros(number: &str) -> String {
    let Some((integer, rest)) = number.split_once('.') else {
        return number.to_string();
    };
    let digits = rest.len()
        - rest
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '_')
            .len();
    let (fraction, suffix) = rest.split_at(digits);
    match fraction.trim_end_matches(['0', '_']) {
        "" => format!("{integer}{suffix}"),
        fraction => format!("{integer}.{fraction}{suffix}"),
    }
}

/// Whether the delimiter at `i` contains nothing but another pair of them.
fn is_doubled(code: &Code<'_>, i: usize) -> bool {
    code.words.get(i + 1) == Some(&code.words[i]) && code.closing[i + 1] + 1 == code.closing[i]
}

/// How many opening delimiters follow each other.
fn open_run(words: &[Word<'_>], i: usize) -> usize {
    let is_open = |w: &&Word<'_>| matches!(w, Punct(b'(' | b'[' | b'{'));
    words[i..].iter().take_while(is_open).count()
}

/// Whether a separator before this word is at the end of a list.
fn ends_list(next: Option<&Word<'_>>) -> bool {
    match next {
        None => true,
        Some(Punct(b)) => matches!(
            b,
            b')' | b']' | b'}' | b'>' | b'|' | b'{' | b'=' | b';' | b','
        ),
        Some(_) => false,
    }
}

/// Whether the `|` after this word is one in front of a pattern.
fn starts_pattern(prev: Option<&Word<'_>>) -> bool {
    match prev {
        Some(Punct(b)) => matches!(b, b'{' | b'}' | b',' | b'(' | b'[' | b']' | b'|' | b':'),
        Some(Text(t)) => t == "let" || t == "for",
        _ => false,
    }
}

/// Whether the brace at `i` is around the body of a closure or match arm.
fn is_body(words: &[Word<'_>], i: usize) -> bool {
    match i.checked_sub(1).map(|i| &words[i]) {
        Some(Punct(b'|')) => true,
        Some(Punct(b'>')) => i > 1 && words[i - 2] == Punct(b'='),
        _ => false,
    }
}
