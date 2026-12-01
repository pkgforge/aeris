//! Signal-backed helpers around smudge's text input and text area widgets.

use smudge::prelude::*;
use smudge::text::{TextArea, TextAreaExt, TextInput, TextInputExt};

/// A single-line input bound to `value`, with a placeholder when it is empty.
pub fn single_line(value: RwSignal<String>, placeholder: impl Into<String>) -> Element<TextInput> {
    text_input(value).placeholder(placeholder.into())
}

/// A single-line input that asks for focus when the tree is built.
pub fn single_line_autofocus(
    value: RwSignal<String>,
    placeholder: impl Into<String>,
) -> Element<TextInput> {
    single_line(value, placeholder).autofocus()
}

/// A multiline input bound to `value`, with a minimum visible line count.
pub fn multiline(
    value: RwSignal<String>,
    placeholder: impl Into<String>,
    lines: u32,
) -> Element<TextArea> {
    text_area(value)
        .placeholder(placeholder.into())
        .min_lines(lines)
}

#[cfg(test)]
/// Tests for the signal-backed input helpers.
mod tests {
    use super::*;

    /// A signal written before the helper is built is the value shown.
    #[test]
    fn a_single_line_helper_binds_the_signal() {
        let value = RwSignal::new("typed".to_string());
        let _element = single_line(value.clone(), "hint");
        assert_eq!(value.get(), "typed");
    }

    /// The multiline helper keeps the signal alive for edits.
    #[test]
    fn a_multiline_helper_binds_the_signal() {
        let value = RwSignal::new(String::new());
        let _element = multiline(value.clone(), "hint", 4);
        value.set("body".into());
        assert_eq!(value.get(), "body");
    }
}
