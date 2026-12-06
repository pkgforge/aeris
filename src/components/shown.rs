//! Conditional children that leave the layout while they are absent.

use std::rc::Rc;

use smudge::core::element::{Element, IntoElement, Slot, show};

/// Mounts what `build` returns while `when` is true, like smudge's `show`,
/// and hides the slot while it is false.
///
/// An empty slot is still a box, so inside a row or column with a gap it
/// would add a gap of its own. A hidden slot is not laid out at all.
pub fn shown<E: IntoElement>(
    when: impl Fn() -> bool + 'static,
    build: impl Fn() -> E + 'static,
) -> Element<Slot> {
    let when = Rc::new(when);
    let visible = Rc::clone(&when);
    show(move || when(), build).hidden(move || !visible())
}
