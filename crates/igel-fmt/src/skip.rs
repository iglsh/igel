//! Module that contains skip related stuffs.

use crate::syntax::ast;
use crate::syntax::pretty as pprust;
use std::collections::HashSet;

/// Track which blocks of code are to be skipped when formatting.
///
/// You can update it by:
///
/// - attributes slice
/// - manually feeding values into the underlying contexts
///
/// Query this context to know if you need to skip a block.
#[derive(Default, Clone)]
pub(crate) struct SkipContext {
    pub(crate) macros: SkipNameContext,
    pub(crate) attributes: SkipNameContext,
}

impl SkipContext {
    pub(crate) fn is_empty(&self) -> bool {
        self.macros.is_empty() && self.attributes.is_empty()
    }

    pub(crate) fn update_with_attrs(&mut self, attrs: &[ast::Attribute]) {
        self.macros.extend(get_skip_names("macros", attrs));
        self.attributes.extend(get_skip_names("attributes", attrs));
    }

    pub(crate) fn update(&mut self, other: SkipContext) {
        let SkipContext { macros, attributes } = other;
        self.macros.update(macros);
        self.attributes.update(attributes);
    }
}

/// Track which names to skip.
///
/// Query this context with a string to know whether to skip it.
#[derive(Clone)]
pub(crate) enum SkipNameContext {
    All,
    Values(HashSet<String>),
}

impl Default for SkipNameContext {
    fn default() -> Self {
        Self::Values(Default::default())
    }
}

impl Extend<String> for SkipNameContext {
    fn extend<T: IntoIterator<Item = String>>(&mut self, iter: T) {
        match self {
            Self::All => {}
            Self::Values(values) => values.extend(iter),
        }
    }
}

impl SkipNameContext {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Values(values) if values.is_empty())
    }

    pub(crate) fn update(&mut self, other: Self) {
        match (self, other) {
            // If we're already skipping everything, nothing more can be added
            (Self::All, _) => {}
            // If we want to skip all, set it
            (this, Self::All) => {
                *this = Self::All;
            }
            // If we have some new values to skip, add them
            (Self::Values(existing_values), Self::Values(new_values)) => {
                existing_values.extend(new_values)
            }
        }
    }

    pub(crate) fn skip(&self, name: &str) -> bool {
        match self {
            Self::All => true,
            Self::Values(values) => values.contains(name),
        }
    }
}

static RUSTFMT: &str = "rustfmt";
static SKIP: &str = "skip";

/// Say if you're playing with `rustfmt`'s skip attribute
pub(crate) fn is_skip_attr(segments: &[ast::PathSegment]) -> bool {
    if segments.len() < 2 || segments[0].ident.to_string() != RUSTFMT {
        return false;
    }
    match segments.len() {
        2 => segments[1].ident.to_string() == SKIP,
        3 => {
            segments[1].ident.to_string() == SKIP
                && ["macros", "attributes"]
                    .iter()
                    .any(|&n| n == pprust::path_segment_to_string(&segments[2]))
        }
        _ => false,
    }
}

fn get_skip_names(kind: &str, attrs: &[ast::Attribute]) -> Vec<String> {
    let mut skip_names = vec![];
    let is_candidate = |attr: &ast::Attribute| match &attr.kind {
        ast::AttrKind::Normal(normal) => normal.path.segments.len() == 3,
        _ => false,
    };
    if !attrs.iter().any(is_candidate) {
        return skip_names;
    }
    let path = format!("{RUSTFMT}::{SKIP}::{kind}");
    for attr in attrs {
        // crate::syntax::ast::Path is implemented partialEq
        // but it is designed for segments.len() == 1
        if let ast::AttrKind::Normal(normal) = &attr.kind
            && pprust::path_to_string(&normal.path) != path
        {
            continue;
        }

        if let Some(list) = attr.meta_item_list() {
            for meta_item_inner in list {
                if let Some(name) = meta_item_inner
                    .meta_item()
                    .and_then(|m| m.path.segments.first())
                    .map(|s| s.ident)
                {
                    skip_names.push(name.to_string());
                }
            }
        }
    }
    skip_names
}
