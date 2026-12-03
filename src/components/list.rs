//! Pieces shared by the virtualized package lists.

use smudge::core::element::{Element, IntoElement};
use smudge::core::style::Edges;
use smudge::core::widget::Panel;
use smudge::prelude::*;

use crate::styles::spacing;

/// The height a package card is assumed to have before it is laid out.
pub const CARD_ESTIMATE: f32 = 84.0;

/// Wraps one list row with the space that separates it from the next.
pub fn spaced_row(row: impl IntoElement) -> Element<Panel> {
    column()
        .width(pct(100.0))
        .min_width(px(0.0))
        .padding_edges(Edges {
            top: 0.0,
            right: 0.0,
            bottom: spacing::SM,
            left: 0.0,
        })
        .child(row)
}
