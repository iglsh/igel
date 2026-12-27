//! Items that are left as they are because their layout would change the code or lose a comment.

use crate::spanned::Spanned;
use crate::syntax::ast::{self, AttrKind, AttrStyle, Attribute, ItemKind, ModKind};
use crate::syntax::span::BytePos;

/// Keeps the innermost item at `at`, or if that is kept already the one before it. The position
/// of the item, `None` if there is none.
pub(crate) fn keep_item_at(items: &mut [Box<ast::Item>], at: BytePos) -> Option<BytePos> {
    let (before, item) = split_at(items, at)?;
    if let Some(item) = item {
        let inner = match &mut item.kind {
            _ if is_kept(&item.attrs) => None,
            ItemKind::Mod(_, _, ModKind::Loaded(items, ..)) => keep_item_at(items, at),
            ItemKind::Impl(imp) => keep_member_at(&mut imp.items, at),
            ItemKind::Trait(trait_) => keep_member_at(&mut trait_.items, at),
            ItemKind::ForeignMod(foreign) => keep_member_at(&mut foreign.items, at),
            _ => None,
        };
        if inner.is_some() {
            return inner;
        }
        if !is_kept(&item.attrs) {
            return Some(keep(&mut item.attrs, item.span));
        }
    }
    let last = before.last_mut().filter(|item| !is_kept(&item.attrs))?;
    Some(keep(&mut last.attrs, last.span))
}

fn keep_member_at<K>(items: &mut [Box<ast::Item<K>>], at: BytePos) -> Option<BytePos>
where
    ast::Item<K>: Spanned,
{
    let (_, item) = split_at(items, at)?;
    let item = item.filter(|item| !is_kept(&item.attrs))?;
    Some(keep(&mut item.attrs, item.span))
}

type Split<'a, T> = (&'a mut [Box<T>], Option<&'a mut Box<T>>);

/// The items before `at` and the one there.
fn split_at<T>(items: &mut [Box<T>], at: BytePos) -> Option<Split<'_, T>>
where
    T: Spanned,
{
    let next = items.partition_point(|item| item.span().hi() <= at);
    let (before, rest) = items.split_at_mut(next);
    let item = rest.first_mut().filter(|item| item.span().lo() <= at);
    (item.is_some() || !before.is_empty()).then_some((before, item))
}

fn is_kept(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| matches!(a.kind, AttrKind::Keep))
}

fn keep(attrs: &mut ast::AttrVec, span: crate::syntax::span::Span) -> BytePos {
    let start = attrs.first().map_or(span, |attr| attr.span).lo();
    let span = span.with_lo(start).shrink_to_lo();
    let keep = Attribute {
        kind: AttrKind::Keep,
        style: AttrStyle::Outer,
        span,
    };
    attrs.insert(0, keep);
    start
}
