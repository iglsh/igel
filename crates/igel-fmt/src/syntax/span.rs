//! Byte positions in one source file.

use std::ops::{Add, Sub};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct BytePos(pub u32);

impl BytePos {
    pub fn to_usize(self) -> usize {
        self.0 as usize
    }

    pub fn from_usize(n: usize) -> BytePos {
        BytePos(n as u32)
    }
}

impl Add for BytePos {
    type Output = BytePos;
    fn add(self, rhs: BytePos) -> BytePos {
        BytePos(self.0 + rhs.0)
    }
}

impl Sub for BytePos {
    type Output = BytePos;
    fn sub(self, rhs: BytePos) -> BytePos {
        BytePos(self.0 - rhs.0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    lo: BytePos,
    hi: BytePos,
}

pub const DUMMY_SP: Span = Span {
    lo: BytePos(0),
    hi: BytePos(0),
};

impl std::fmt::Debug for Span {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}..{}", self.lo.0, self.hi.0)
    }
}

impl Span {
    pub fn new(lo: BytePos, hi: BytePos) -> Span {
        if lo <= hi {
            Span { lo, hi }
        } else {
            Span { lo: hi, hi: lo }
        }
    }

    pub fn lo(self) -> BytePos {
        self.lo
    }

    pub fn hi(self) -> BytePos {
        self.hi
    }

    pub fn is_empty(self) -> bool {
        self.lo == self.hi
    }

    pub fn to(self, end: Span) -> Span {
        Span {
            lo: self.lo.min(end.lo),
            hi: self.hi.max(end.hi),
        }
    }

    /// From the end of `self` to the start of `end`.
    pub fn between(self, end: Span) -> Span {
        Span::new(self.hi, end.lo)
    }

    pub fn with_lo(self, lo: BytePos) -> Span {
        Span::new(lo, self.hi)
    }

    pub fn with_hi(self, hi: BytePos) -> Span {
        Span::new(self.lo, hi)
    }

    pub fn shrink_to_lo(self) -> Span {
        Span {
            lo: self.lo,
            hi: self.lo,
        }
    }

    pub fn shrink_to_hi(self) -> Span {
        Span {
            lo: self.hi,
            hi: self.hi,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spanned<T> {
    pub node: T,
    pub span: Span,
}

pub fn respan<T>(span: Span, node: T) -> Spanned<T> {
    Spanned { node, span }
}
