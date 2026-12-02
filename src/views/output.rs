//! The panel that shows what a manager wrote while it worked.
//!
//! A card has room for one shortened line, which is enough to see that
//! something is happening and not enough to read what it was. This keeps every
//! line whole, and keeps them after the work ends so a failure can still be
//! read back.

use smudge::core::channel::UiSender;
use smudge::core::element::AnyElement;
use smudge::core::reactive::RwSignal;
use smudge::core::style::px;
use smudge::prelude::*;
use smudge::text::{FontFamily, GenericFamily};
use smudge::widgets::ScrollExt;

use crate::app::{AppMessage, AppState, UiSignals};
use crate::components::button::labeled_button;
use crate::styles::{font_size, radius, spacing};

/// Whether the output for an operation is worth offering at all.
pub fn has_output(state: &AppState, key: &str) -> bool {
    state
        .output_log
        .get(key)
        .is_some_and(|lines| !lines.is_empty())
}

/// Whether the output panel for this operation is open.
pub fn output_is_open(state: &AppState, key: &str) -> bool {
    state.open_log.as_deref() == Some(key)
}

/// The label a card shows while it works, opening the output when present.
pub fn status_pill(
    state: &AppState,
    signals: &UiSignals,
    key: &str,
    label_text: String,
) -> AnyElement {
    status_pill_owned(
        state.ui_sender.clone(),
        signals.output_open.clone(),
        has_output(state, key),
        key,
        label_text,
    )
}

/// Builds a status pill from owned mirrors, for rows built after the page.
pub fn status_pill_owned(
    sender: Option<UiSender<AppMessage>>,
    arrow: RwSignal<Option<String>>,
    has_output: bool,
    key: &str,
    label_text: String,
) -> AnyElement {
    status_pill_owned_with(sender, arrow, has_output, key, move || label_text.clone())
}

/// Builds a status pill whose label and output availability are both reactive.
pub fn status_pill_reactive(
    sender: Option<UiSender<AppMessage>>,
    arrow: RwSignal<Option<String>>,
    has_output: impl Fn() -> bool + 'static,
    key: &str,
    label_text: impl Fn() -> String + 'static,
) -> AnyElement {
    let has_output = std::rc::Rc::new(has_output);
    let label_text = std::rc::Rc::new(label_text);
    let pill = row()
        .grow(1.0)
        .padding(px(14.0))
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER);

    let text_for_pill = label_text.clone();
    let output_for_pill = has_output.clone();
    let arrow_signal = arrow.clone();
    let toggling = key.to_string();
    let pill_key = key.to_string();
    pill.on_press(move || {
        if !output_for_pill() {
            return;
        }
        if let Some(sender) = &sender {
            let _ = sender.send(AppMessage::ToggleOutput {
                key: toggling.clone(),
            });
        }
    })
    .child(label(move || text_for_pill()).text_size(font_size::SMALL))
    .child(
        label(move || {
            if arrow_signal.get().as_deref() == Some(pill_key.as_str()) {
                "▴".to_string()
            } else {
                "▾".to_string()
            }
        })
        .text_size(font_size::SMALL)
        .hidden(move || !has_output()),
    )
    .into_any()
}

/// Builds a status pill whose label is read from a mirror on every repaint.
pub fn status_pill_owned_with(
    sender: Option<UiSender<AppMessage>>,
    arrow: RwSignal<Option<String>>,
    has_output: bool,
    key: &str,
    label_text: impl Fn() -> String + 'static,
) -> AnyElement {
    let label_text = std::rc::Rc::new(label_text);
    let pill = row()
        .grow(1.0)
        .padding(px(14.0))
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER);

    if !has_output {
        let label_text = label_text.clone();
        return pill
            .child(label(move || label_text()).text_size(font_size::SMALL))
            .into_any();
    }

    let text_for_pill = label_text.clone();
    let toggling = key.to_string();
    let pill_key = key.to_string();
    pill.on_press(move || {
        if let Some(sender) = &sender {
            let _ = sender.send(AppMessage::ToggleOutput {
                key: toggling.clone(),
            });
        }
    })
    .child(label(move || text_for_pill()).text_size(font_size::SMALL))
    .child(
        label(move || {
            if arrow.get().as_deref() == Some(pill_key.as_str()) {
                "▴".to_string()
            } else {
                "▾".to_string()
            }
        })
        .text_size(font_size::SMALL),
    )
    .into_any()
}

/// The open panel for one operation, titled with whose output it is.
pub fn render_output_log(
    state: &AppState,
    signals: &UiSignals,
    key: &str,
    titled: &str,
) -> impl IntoElement {
    render_output_log_owned(
        state.ui_sender.clone(),
        signals.output_open.clone(),
        signals.output_lines.clone(),
        key,
        titled,
    )
}

/// Builds an output panel from owned mirrors, for rows built after the page.
pub fn render_output_log_owned(
    sender: Option<UiSender<AppMessage>>,
    open: RwSignal<Option<String>>,
    lines: RwSignal<Vec<String>>,
    key: &str,
    titled: &str,
) -> impl IntoElement {
    let closing = key.to_string();
    let header = row()
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .width(pct(100.0))
        .child(
            label(titled.to_string())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        )
        .child(
            labeled_button(
                label("Hide")
                    .text_size(font_size::CAPTION)
                    .text_color(ColorToken::TEXT_MUTED),
            )
            .accessible_label("Hide")
            .shrink(0.0)
            .padding_xy(Size {
                width: spacing::XS,
                height: spacing::XXXS,
            })
            .corner_radius(radius::SM)
            .background(Color::TRANSPARENT)
            .hover(|style| style.background(ColorToken::SURFACE_HOVER))
            .on_press(move || {
                if let Some(sender) = &sender {
                    let _ = sender.send(AppMessage::ToggleOutput {
                        key: closing.clone(),
                    });
                }
            }),
        );

    let body = label(move || lines.get().join("\n"))
        .text_size(font_size::CAPTION)
        .family(FontFamily::from(GenericFamily::Monospace));

    let is_open = open.clone();
    let panel_key = key.to_string();
    let root_open = open;
    let root_key = key.to_string();
    let follow = RwSignal::new(true);
    column()
        .width(pct(100.0))
        .hidden(move || root_open.get().as_deref() != Some(root_key.as_str()))
        .padding(px(spacing::MD))
        .corner_radius(radius::MD)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(header)
        .child(
            scroll(body)
                .follow_end(follow)
                .max_height(px(180.0))
                .hidden(move || is_open.get().as_deref() != Some(panel_key.as_str())),
        )
}

#[cfg(test)]
/// Tests for the output panel helpers.
mod tests {
    use super::*;

    /// A missing output log has nothing to offer.
    #[test]
    fn has_output_is_false_when_the_log_is_empty() {
        let state = AppState::default();
        assert!(!has_output(&state, "soar:pkg"));
    }

    /// Appending more than five hundred lines drops the oldest.
    #[test]
    fn a_five_hundred_and_first_line_drops_the_first() {
        let mut state = AppState::default();
        let key = "soar:pkg";
        for index in 0..=500 {
            crate::app::apply(
                &mut state,
                AppMessage::ProgressStatus {
                    adapter_id: "soar".into(),
                    package_id: "pkg".into(),
                    message: format!("line-{index}"),
                },
            );
        }
        let lines = state.output_log.get(key).expect("log exists");
        assert_eq!(lines.len(), 500);
        assert_eq!(lines.front().map(String::as_str), Some("line-1"));
    }

    /// The open key is compared exactly.
    #[test]
    fn output_is_open_matches_the_selected_key() {
        let mut state = AppState::default();
        state.open_log = Some("soar:pkg".into());
        assert!(output_is_open(&state, "soar:pkg"));
        assert!(!output_is_open(&state, "soar:other"));
    }
}
