//! What pieces of code were laid out to, so that the same text at the same indentation is not laid
//! out again: closures and blocks are tried in several ways with the same statements in them, and
//! changed files are formatted a second time, where most of the text is known already.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

use crate::shape::Indent;

#[derive(Default)]
pub(crate) struct Layouts(RefCell<HashMap<Key, Layout, BuildHasherDefault<TakeHash>>>);

#[derive(Clone)]
pub(crate) enum Layout {
    /// The text stays as it is.
    Same,
    Text(Rc<str>),
}

/// What decides about the layout of a piece of code, apart from the configuration.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    text: u64,
    len: usize,
    indent: (usize, usize),
    kind: u8,
}

impl Key {
    /// `kind` tells apart what is laid out in different ways.
    pub(crate) fn new(text: &str, indent: Indent, kind: u8) -> Key {
        Key {
            text: hash(text.as_bytes()),
            len: text.len(),
            indent: (indent.block_indent, indent.alignment),
            kind,
        }
    }
}

impl std::hash::Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let rest = self.indent.0 << 8 ^ self.indent.1 << 16 ^ self.kind as usize;
        state.write_u64(self.text ^ rest as u64);
    }
}

impl Layouts {
    pub(crate) fn get(&self, key: &Key) -> Option<Layout> {
        self.0.borrow().get(key).cloned()
    }

    pub(crate) fn insert(&self, key: Key, layout: Layout) {
        self.0.borrow_mut().insert(key, layout);
    }

    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

/// The hash of a key is there already.
#[derive(Default)]
struct TakeHash(u64);

impl Hasher for TakeHash {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, _: &[u8]) {
        unreachable!("keys are written as one number")
    }

    fn write_u64(&mut self, hash: u64) {
        self.0 = hash;
    }
}

/// Multiplies 16 bytes at a time into the hash.
fn hash(bytes: &[u8]) -> u64 {
    let mix = |a: u64, b: u64| {
        let product = u128::from(a) * u128::from(b);
        product as u64 ^ (product >> 64) as u64
    };
    let word = |bytes: &[u8]| {
        let mut word = [0; 8];
        word[..bytes.len()].copy_from_slice(bytes);
        u64::from_le_bytes(word)
    };
    let (chunks, rest) = bytes.as_chunks::<16>();
    let mut hash = 0x9e37_79b9_7f4a_7c15 ^ bytes.len() as u64;
    for chunk in chunks {
        hash = mix(
            word(&chunk[..8]) ^ hash,
            word(&chunk[8..]) ^ 0xe703_7ed1_a0b4_28db,
        );
    }
    // The last 16 bytes, some of them again, or all if there are fewer.
    let (a, b) = match bytes.last_chunk::<16>() {
        _ if rest.is_empty() => (0, 0),
        Some(last) => (word(&last[..8]), word(&last[8..])),
        None => {
            let (a, b) = rest.split_at(rest.len().min(8));
            (word(a), word(b))
        }
    };
    hash = mix(a ^ hash, b ^ 0x8ebc_6af0_9c88_c6e3);
    mix(hash, 0x5899_65cc_7537_4cc3)
}
