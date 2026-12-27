//! The text behind spans.
//!
//! `SpanUtils` is ported from rustfmt.

use std::cell::OnceCell;
use std::rc::Rc;

use memchr::memchr_iter;

use crate::comment::{FindUncommented, comment_marks};
use crate::syntax::span::{BytePos, Span};

/// The source of a file.
pub(crate) struct SnippetProvider {
    src: Rc<str>,
    line_starts: OnceCell<Vec<u32>>,
    /// Where `//` and `/*` are, also those in strings.
    comment_marks: OnceCell<Vec<u32>>,
}

/// First and last line, counted from 1.
#[derive(Clone, Copy)]
pub(crate) struct LineRange {
    pub(crate) lo: usize,
    pub(crate) hi: usize,
}

impl SnippetProvider {
    pub(crate) fn new(src: Rc<str>) -> SnippetProvider {
        SnippetProvider {
            src,
            line_starts: OnceCell::new(),
            comment_marks: OnceCell::new(),
        }
    }

    pub(crate) fn span_to_snippet(&self, span: Span) -> Option<&str> {
        self.src.get(span.lo().to_usize()..span.hi().to_usize())
    }

    pub(crate) fn entire_snippet(&self) -> &Rc<str> {
        &self.src
    }

    pub(crate) fn end_pos(&self) -> BytePos {
        BytePos::from_usize(self.src.len())
    }

    /// The line, counted from 1.
    pub(crate) fn line_of_byte_pos(&self, pos: BytePos) -> usize {
        let starts = self.line_starts.get_or_init(|| {
            let after = memchr_iter(b'\n', self.src.as_bytes()).map(|i| i as u32 + 1);
            std::iter::once(0).chain(after).collect()
        });
        starts.partition_point(|start| *start <= pos.0)
    }

    /// Whether there is what begins a comment, which can also be in a string.
    pub(crate) fn may_have_comment(&self, span: Span) -> bool {
        let marks = self
            .comment_marks
            .get_or_init(|| comment_marks(&self.src).map(|mark| mark as u32).collect());
        let next = marks.partition_point(|mark| *mark < span.lo().0);
        marks.get(next).is_some_and(|mark| mark + 1 < span.hi().0)
    }

    pub(crate) fn lookup_line_range(&self, span: Span) -> LineRange {
        LineRange {
            lo: self.line_of_byte_pos(span.lo()),
            hi: self.line_of_byte_pos(span.hi()),
        }
    }
}

pub(crate) trait SpanUtils {
    fn span_after(&self, original: Span, needle: &str) -> BytePos;
    fn span_after_last(&self, original: Span, needle: &str) -> BytePos;
    fn span_before(&self, original: Span, needle: &str) -> BytePos;
    fn span_before_last(&self, original: Span, needle: &str) -> BytePos;
    fn opt_span_after(&self, original: Span, needle: &str) -> Option<BytePos>;
    fn opt_span_before(&self, original: Span, needle: &str) -> Option<BytePos>;
}

impl SpanUtils for SnippetProvider {
    fn span_after(&self, original: Span, needle: &str) -> BytePos {
        self.opt_span_after(original, needle)
            .unwrap_or_else(|| panic!("no `{needle}` in {original:?}"))
    }

    fn span_before(&self, original: Span, needle: &str) -> BytePos {
        self.opt_span_before(original, needle)
            .unwrap_or_else(|| panic!("no `{needle}` in {original:?}"))
    }

    fn span_before_last(&self, original: Span, needle: &str) -> BytePos {
        self.span_after_last(original, needle) - BytePos(1)
    }

    fn span_after_last(&self, original: Span, needle: &str) -> BytePos {
        let snippet = self.span_to_snippet(original).unwrap();
        let mut offset = 0;
        while let Some(additional_offset) = snippet[offset..].find_uncommented(needle) {
            offset += additional_offset + needle.len();
        }
        original.lo() + BytePos(offset as u32)
    }

    fn opt_span_after(&self, original: Span, needle: &str) -> Option<BytePos> {
        self.opt_span_before(original, needle)
            .map(|pos| pos + BytePos(needle.len() as u32))
    }

    fn opt_span_before(&self, original: Span, needle: &str) -> Option<BytePos> {
        let snippet = self.span_to_snippet(original)?;
        let offset = snippet.find_uncommented(needle)?;
        Some(original.lo() + BytePos(offset as u32))
    }
}
