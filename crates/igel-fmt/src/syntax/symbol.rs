//! Interned names. Keywords have fixed indices, so that telling them apart is one comparison.

use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;

use super::span::Span;

/// A name in the interner of the current thread.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Symbol(u32, PhantomData<*const ()>);

/// Names are short, so this takes them eight bytes at a time.
fn hash(name: &[u8]) -> u32 {
    let mix = |hash: u64, part: u64| {
        let product = u128::from(hash ^ part) * 0x9e37_79b9_7f4a_7c15;
        (product as u64) ^ (product >> 64) as u64
    };
    let mut hash = name.len() as u64 ^ 0x243f_6a88_85a3_08d3;
    let mut chunks = name.chunks_exact(8);
    for chunk in &mut chunks {
        hash = mix(hash, u64::from_le_bytes(chunk.try_into().unwrap()));
    }
    let mut last = 0;
    for byte in chunks.remainder() {
        last = last << 8 | u64::from(*byte);
    }
    hash = mix(hash, last);
    (hash ^ hash >> 32) as u32
}

struct Interner {
    /// Leaked: a thread keeps each distinct name once, for as long as the process runs.
    names: Vec<&'static str>,
    /// The hash of a name and its place in `names`, at the first free slot from that of its hash
    /// on. At most half of the slots are taken.
    slots: Vec<Option<(u32, u32)>>,
}

impl Interner {
    fn new() -> Interner {
        let mut interner = Interner {
            names: Vec::with_capacity(1024),
            slots: vec![None; 4096],
        };
        for name in PREDEFINED {
            interner.intern(name);
        }
        interner
    }

    fn intern(&mut self, name: &str) -> u32 {
        let hash = hash(name.as_bytes());
        let mut slot = self.first_slot(hash);
        while let Some((other_hash, i)) = self.slots[slot] {
            if other_hash == hash && self.names[i as usize] == name {
                return i;
            }
            slot = self.next_slot(slot);
        }
        let i = self.names.len() as u32;
        self.names.push(Box::leak(name.into()));
        self.slots[slot] = Some((hash, i));
        if self.names.len() * 2 > self.slots.len() {
            self.grow();
        }
        i
    }

    fn first_slot(&self, hash: u32) -> usize {
        hash as usize & (self.slots.len() - 1)
    }

    fn next_slot(&self, slot: usize) -> usize {
        (slot + 1) & (self.slots.len() - 1)
    }

    fn grow(&mut self) {
        let len = self.slots.len() * 4;
        let taken = std::mem::replace(&mut self.slots, vec![None; len]);
        for entry in taken.into_iter().flatten() {
            let mut slot = self.first_slot(entry.0);
            while self.slots[slot].is_some() {
                slot = self.next_slot(slot);
            }
            self.slots[slot] = Some(entry);
        }
    }
}

thread_local! {
    static INTERNER: RefCell<Interner> = RefCell::new(Interner::new());
}

impl Symbol {
    const fn predefined(i: u32) -> Symbol {
        Symbol(i, PhantomData)
    }

    pub fn intern(name: &str) -> Symbol {
        Symbol(INTERNER.with(|i| i.borrow_mut().intern(name)), PhantomData)
    }

    pub fn as_str(self) -> &'static str {
        match PREDEFINED.get(self.0 as usize) {
            Some(name) => name,
            None => INTERNER.with(|i| i.borrow().names[self.0 as usize]),
        }
    }

    pub fn is_reserved(self, edition: Edition) -> bool {
        self.0 <= kw::Yield.0
            || (self.0 <= kw::Try.0 && edition >= Edition::Edition2018)
            || (self == kw::Gen && edition >= Edition::Edition2024)
    }

    pub fn is_path_segment_keyword(self) -> bool {
        matches!(
            self,
            kw::Super | kw::SelfLower | kw::SelfUpper | kw::Crate | kw::PathRoot | kw::DollarCrate
        )
    }

    pub fn is_bool_lit(self) -> bool {
        self == kw::True || self == kw::False
    }
}

impl fmt::Debug for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Symbol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub enum Edition {
    #[default]
    Edition2015,
    Edition2018,
    Edition2021,
    Edition2024,
}

impl std::str::FromStr for Edition {
    type Err = ();

    fn from_str(s: &str) -> Result<Edition, ()> {
        Ok(match s {
            "2015" => Edition::Edition2015,
            "2018" => Edition::Edition2018,
            "2021" => Edition::Edition2021,
            "2024" => Edition::Edition2024,
            _ => return Err(()),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Ident {
    pub name: Symbol,
    pub span: Span,
    /// Written `r#name` (`'r#name` for a lifetime).
    pub raw: bool,
}

impl Ident {
    pub fn new(name: Symbol, span: Span) -> Ident {
        Ident {
            name,
            span,
            raw: false,
        }
    }

    pub fn as_str(&self) -> &'static str {
        self.name.as_str()
    }
}

impl fmt::Debug for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}@{:?}", self.span)
    }
}

impl fmt::Display for Ident {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.raw, self.as_str().strip_prefix('\'')) {
            (true, Some(name)) => write!(f, "'r#{name}"),
            (true, None) => write!(f, "r#{}", self.name),
            (false, _) => f.write_str(self.as_str()),
        }
    }
}

macro_rules! predefine {
    ($($name:ident: $text:literal,)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        #[repr(u32)]
        enum Index { $($name,)* }

        const PREDEFINED: &[&str] = &[$($text,)*];

        #[allow(non_upper_case_globals)]
        pub mod kw {
            use super::{Index, Symbol};
            $(pub const $name: Symbol = Symbol::predefined(Index::$name as u32);)*
        }
    };
}

// The order matters: see `Symbol::is_reserved`.
predefine! {
    Empty: "",
    DollarCrate: "$crate",
    PathRoot: "{{root}}",
    Underscore: "_",
    As: "as",
    Break: "break",
    Const: "const",
    Continue: "continue",
    Crate: "crate",
    Else: "else",
    Enum: "enum",
    Extern: "extern",
    False: "false",
    Fn: "fn",
    For: "for",
    If: "if",
    Impl: "impl",
    In: "in",
    Let: "let",
    Loop: "loop",
    Match: "match",
    Mod: "mod",
    Move: "move",
    Mut: "mut",
    Pub: "pub",
    Ref: "ref",
    Return: "return",
    SelfLower: "self",
    SelfUpper: "Self",
    Static: "static",
    Struct: "struct",
    Super: "super",
    Trait: "trait",
    True: "true",
    Type: "type",
    Unsafe: "unsafe",
    Use: "use",
    Where: "where",
    While: "while",
    Abstract: "abstract",
    Become: "become",
    Box: "box",
    Do: "do",
    Final: "final",
    Macro: "macro",
    Override: "override",
    Priv: "priv",
    Typeof: "typeof",
    Unsized: "unsized",
    Virtual: "virtual",
    Yield: "yield",
    Async: "async",
    Await: "await",
    Dyn: "dyn",
    Try: "try",
    Gen: "gen",
    UnderscoreLifetime: "'_",
    Auto: "auto",
    Bikeshed: "bikeshed",
    Builtin: "builtin",
    Catch: "catch",
    CfgAttr: "cfg_attr",
    ContractEnsures: "contract_ensures",
    ContractRequires: "contract_requires",
    Default: "default",
    Deref: "deref",
    Derive: "derive",
    Doc: "doc",
    Is: "is",
    MacroRules: "macro_rules",
    MacroUse: "macro_use",
    Null: "null",
    Path: "path",
    Pin: "pin",
    Raw: "raw",
    Reuse: "reuse",
    Safe: "safe",
    Union: "union",
    Yeet: "yeet",
}

/// Names that are not keywords, under the name rustc has for them.
pub mod sym {
    pub use super::kw::{
        CfgAttr as cfg_attr, Derive as derive, Doc as doc, MacroUse as macro_use, Path as path,
    };
}
