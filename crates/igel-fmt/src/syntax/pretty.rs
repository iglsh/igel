//! Printing of small pieces of the tree, as `rustc_ast_pretty` does.

use super::ast::{Path, PathSegment};
use super::symbol::kw;

/// The path without generic arguments.
pub fn path_to_string(path: &Path) -> String {
    let segments: Vec<_> = path.segments.iter().map(path_segment_to_string).collect();
    segments.join("::")
}

pub fn path_segment_to_string(segment: &PathSegment) -> String {
    if segment.ident.name == kw::PathRoot {
        String::new()
    } else {
        segment.ident.to_string()
    }
}
