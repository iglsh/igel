//! Where the comments of a text are, without looking at every character.

use std::ops::Range;

use memchr::{memchr, memchr2, memchr3};

/// The comments of a text in order. A line comment includes its newline.
pub(super) struct Comments<'a> {
    text: &'a [u8],
    /// Up to where the text is known, always outside of strings and comments.
    pos: usize,
}

impl<'a> Comments<'a> {
    pub(super) fn new(text: &'a str) -> Comments<'a> {
        Comments::starting_at(text, 0)
    }

    pub(super) fn starting_at(text: &'a str, pos: usize) -> Comments<'a> {
        Comments {
            text: text.as_bytes(),
            pos,
        }
    }

    /// The next comment if it starts before `limit`.
    pub(super) fn next_before(&mut self, limit: usize) -> Option<Range<usize>> {
        let text = self.text;
        let limit = limit.min(text.len());
        let mut from = self.pos;
        while from < limit {
            let found = memchr3(b'/', b'"', b'\'', &text[from..limit])? + from;
            let next = text.get(found + 1);
            let end = match text[found] {
                b'/' => match next {
                    Some(b'/') => {
                        self.pos = line_comment_end(text, found);
                        return Some(found..self.pos);
                    }
                    Some(b'*') => {
                        self.pos = block_comment_end(text, found);
                        return Some(found..self.pos);
                    }
                    _ => found + 1,
                },
                b'"' => match raw_string_hashes(&text[self.pos..found]) {
                    Some(hashes) => raw_string_end(text, found + 1, hashes),
                    None => quoted_end(text, found + 1, b'"'),
                },
                _ if is_char(text, found + 1) => quoted_end(text, found + 1, b'\''),
                _ => found + 1,
            };
            if end > found + 1 {
                self.pos = end;
            }
            from = end;
        }
        None
    }
}

impl Iterator for Comments<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        self.next_before(self.text.len())
    }
}

fn line_comment_end(text: &[u8], start: usize) -> usize {
    memchr(b'\n', &text[start..]).map_or(text.len(), |newline| start + newline + 1)
}

/// The end of a block comment, in which a string can have a `/*` but not a `*/`.
fn block_comment_end(text: &[u8], start: usize) -> usize {
    let mut depth = 1;
    let mut in_string = false;
    let mut pos = start + 2;
    while let Some(found) = memchr3(b'/', b'*', b'"', &text[pos.min(text.len())..]) {
        let at = pos + found;
        pos = at + 1;
        match (text[at], text.get(pos)) {
            (b'"', _) => in_string = !in_string,
            (b'*', Some(b'/')) => {
                pos += 1;
                in_string = false;
                depth -= 1;
                if depth == 0 {
                    return pos;
                }
            }
            (b'/', Some(b'*')) if !in_string => {
                pos += 1;
                depth += 1;
            }
            _ => {}
        }
    }
    text.len()
}

/// The number of `#` if a quote after `before` begins a raw string.
fn raw_string_hashes(before: &[u8]) -> Option<usize> {
    let hashes = before.iter().rev().take_while(|b| **b == b'#').count();
    (before.iter().rev().nth(hashes) == Some(&b'r')).then_some(hashes)
}

fn raw_string_end(text: &[u8], start: usize, hashes: usize) -> usize {
    let mut pos = start;
    while let Some(quote) = memchr(b'"', &text[pos..]) {
        pos += quote + 1;
        let after = &text[pos..];
        if after.len() >= hashes && after[..hashes].iter().all(|b| *b == b'#') {
            return pos + hashes;
        }
    }
    text.len()
}

fn quoted_end(text: &[u8], start: usize, quote: u8) -> usize {
    let mut pos = start;
    while let Some(found) = memchr2(quote, b'\\', text.get(pos..).unwrap_or_default()) {
        pos += found + 1;
        if text[pos - 1] == quote {
            return pos;
        }
        pos += 1;
    }
    text.len()
}

/// Whether a character begins at `start`, after its quote, and not a lifetime.
fn is_char(text: &[u8], start: usize) -> bool {
    let Some(first) = text.get(start) else {
        return false;
    };
    let len = match first {
        b'\\' => return true,
        0..0x80 => 1,
        0x80..0xe0 => 2,
        0xe0..0xf0 => 3,
        0xf0.. => 4,
    };
    text.get(start + len) == Some(&b'\'')
}
