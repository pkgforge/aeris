//! Push buttons whose label the caller styles.

use smudge::core::element::{Element, Value};
use smudge::core::semantics::Role;
use smudge::core::widget::Panel;
use smudge::prelude::*;
use smudge::text::Label;

use crate::styles::{font_size, radius, spacing};

/// Builds a push button around `text`, a label the caller has already sized.
///
/// It presses and answers Enter and Space like smudge's `button`, but draws
/// nothing of its own: no border, and no hover or pressed fill, so a colored
/// button keeps its color under the pointer unless the caller adds a hover.
pub fn labeled_button(text: Element<Label>) -> Element<Panel> {
    panel()
        .padding_xy(Size {
            width: 12.0,
            height: 6.0,
        })
        .corner_radius(RadiusToken::MEDIUM)
        .background(ColorToken::SURFACE)
        .cursor(Cursor::Pointer)
        .focusable()
        .activate_on_keys()
        .role(Role::Button)
        .child(text)
}

/// Builds a push button showing `text` at `size` logical pixels.
pub fn sized_button(text: impl Into<Value<String>>, size: f32) -> Element<Panel> {
    let text = text.into();
    labeled_button(label(text.clone()).text_size(size)).accessible_label(text)
}

/// Builds the outlined button page headers use for actions like Sync and
/// Refresh, which lightens under the pointer.
pub fn toolbar_button(text: impl Into<Value<String>>) -> Element<Panel> {
    outlined_button(text).padding_xy(Size {
        width: 14.0,
        height: spacing::XS,
    })
}

/// Builds a small surface button with a one pixel border that lightens under
/// the pointer.
pub fn outlined_button(text: impl Into<Value<String>>) -> Element<Panel> {
    sized_button(text, font_size::SMALL)
        .corner_radius(radius::MD)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
}

/// Builds the bordered secondary action of a dialog, such as Cancel, with
/// its label at `size` logical pixels.
pub fn dialog_button(text: impl Into<Value<String>>, size: f32) -> Element<Panel> {
    sized_button(text, size)
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::XS,
        })
        .corner_radius(radius::MD)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
}

/// Builds the filled primary action of a dialog, such as Save, with its
/// label at `size` logical pixels.
pub fn primary_dialog_button(text: impl Into<Value<String>>, size: f32) -> Element<Panel> {
    sized_button(text, size)
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::XS,
        })
        .corner_radius(radius::MD)
        .primary()
}

/// Builds one bordered choice in a dialog's list of options.
pub fn choice_button(text: impl Into<Value<String>>) -> Element<Panel> {
    sized_button(text, font_size::HEADING)
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::SM,
        })
        .corner_radius(radius::MD)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
}
