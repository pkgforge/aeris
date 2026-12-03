//! The overlays drawn above the shell: transient messages, a manager's
//! question, a held-back action's confirmation, the run picker, and the two
//! editors.
//!
//! Each overlay reads the state it is given and sends an [`AppMessage`] when
//! the person acts. Nothing here calls an adapter or changes the machine;
//! the message pump applies the answers the overlays collect. The root mounts
//! them in the fixed order recorded by [`overlay_order`].

use smudge::core::channel::UiSender;
use smudge::core::element::{Layer, Placement};
use smudge::core::reactive::RwSignal;
use smudge::prelude::*;

use crate::app::{AppMessage, AppState, ConfirmAction, EscapeTarget, ToastLevel, UiSignals};
use crate::components::button::{
    choice_button, dialog_button, outlined_button, primary_dialog_button,
};
use crate::core::privilege::PackageMode;
use crate::styles::{font_size, radius, spacing};
use crate::theme::current_theme;

/// The maximum width of one toast, in logical pixels.
pub const TOAST_MAX_WIDTH: f32 = 420.0;
/// Horizontal padding inside a toast, in logical pixels.
pub const TOAST_PADDING_H: f32 = 16.0;
/// Vertical padding inside a toast, in logical pixels.
pub const TOAST_PADDING_V: f32 = 8.0;
/// The corner radius of a toast, in logical pixels.
pub const TOAST_RADIUS: f32 = 6.0;
/// The font size of a toast's message, in logical pixels.
pub const TOAST_TEXT_SIZE: f32 = 13.0;
/// The most lines a toast's message may occupy.
pub const TOAST_MAX_LINES: u32 = 4;
/// The gap between adjacent toasts, in logical pixels.
pub const TOAST_GAP: f32 = 8.0;
/// The margin from the window's bottom and right edges, in logical pixels.
pub const TOAST_MARGIN: f32 = 20.0;
/// How much of a level's color fills a toast's background.
pub const TOAST_BACKGROUND_ALPHA: f32 = 0.15;
/// How much of a level's color a toast's border carries.
pub const TOAST_BORDER_ALPHA: f32 = 0.3;
/// The width of a question dialog, in logical pixels.
pub const QUESTION_WIDTH: f32 = 560.0;
/// The width of a settings editor, in logical pixels.
pub const SETTINGS_EDIT_WIDTH: f32 = 640.0;

/// The overlays the root mounts, in the order they are drawn.
///
/// The output log is absent on purpose: the three view cards embed it
/// themselves. The resize edges belong to the window frame, after these.
pub const OVERLAY_ORDER: [&str; 6] = [
    "toasts",
    "question",
    "confirm",
    "run_picker",
    "settings_edit",
    "manifest_edit",
];

/// Returns the overlay names in the order the root mounts them.
pub fn overlay_order() -> &'static [&'static str] {
    &OVERLAY_ORDER
}

/// Converts one palette entry and an alpha fraction into an RGBA color.
fn tinted(color: [f32; 4], alpha: f32) -> Color {
    let [h, s, l, _] = color;
    let hue = h * 360.0;
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let second = chroma * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let light = l - chroma / 2.0;
    let (r, g, b) = if hue < 60.0 {
        (chroma, second, 0.0)
    } else if hue < 120.0 {
        (second, chroma, 0.0)
    } else if hue < 180.0 {
        (0.0, chroma, second)
    } else if hue < 240.0 {
        (0.0, second, chroma)
    } else if hue < 300.0 {
        (second, 0.0, chroma)
    } else {
        (chroma, 0.0, second)
    };
    let channel = |value: f32| ((value * 255.0 + 0.5).floor()).clamp(0.0, 255.0) as u8;
    Color::rgba(
        channel(r + light),
        channel(g + light),
        channel(b + light),
        channel(alpha),
    )
}

/// The fill and border a toast of `level` paints with, from the chosen theme.
fn toast_colors(level: ToastLevel, theme: crate::app::AppTheme) -> (Color, Color) {
    let palette = current_theme(theme);
    let color = match level {
        ToastLevel::Success => palette.success,
        ToastLevel::Error => palette.danger,
        ToastLevel::Info => palette.primary,
    };
    (
        tinted(color, TOAST_BACKGROUND_ALPHA),
        tinted(color, TOAST_BORDER_ALPHA),
    )
}

/// Builds the overlay stack above the application shell.
///
/// The toasts draw in their own layer so a dialog cannot hide them. Each
/// dialog below is mounted only while its state is present, so a closed
/// overlay costs nothing.
pub fn view(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let toasts = toast_layer(signals);
    let question = question_dialog(state, signals);
    let confirm = confirm_dialog(state, signals);
    let picker = run_picker(state, signals);
    let settings_edit = settings_edit_modal(state, signals);
    let manifest_edit = manifest_edit_modal(state, signals);

    column()
        .child(toasts)
        .child(question)
        .child(confirm)
        .child(picker)
        .child(settings_edit)
        .child(manifest_edit)
}

/// Builds the bottom-right, custom toast overlay.
fn toast_layer(signals: &UiSignals) -> impl IntoElement {
    use smudge::core::element::for_each;

    let open = signals.toasts_open.clone();
    let cards = signals.toasts.clone();
    let theme_signal = signals.selected_theme.clone();
    panel().overlay_in(Layer::Toast, open, Placement::BottomRight, move || {
        let cards = cards.clone();
        let theme_signal = theme_signal.clone();
        column()
            .margin(px(TOAST_MARGIN))
            .align_items(Align::End)
            .child(
                for_each(
                    move || cards.get(),
                    |card| card.id,
                    move |card| {
                        let theme = theme_signal.get();
                        toast_card(&card.message, card.level, theme)
                    },
                )
                .column()
                .gap(Size {
                    width: TOAST_GAP,
                    height: TOAST_GAP,
                }),
            )
    })
}

/// Builds one toast with the level's tinted background and border.
fn toast_card(
    message: &str,
    level: ToastLevel,
    theme: crate::app::AppTheme,
) -> impl IntoElement + use<> {
    let (background, border) = toast_colors(level, theme);
    column()
        .padding_xy(Size {
            width: TOAST_PADDING_H,
            height: TOAST_PADDING_V,
        })
        .background(background)
        .border(1.0)
        .border_color(border)
        .corner_radius(TOAST_RADIUS)
        .child(
            label(message.to_string())
                .text_size(TOAST_TEXT_SIZE)
                .max_lines(Some(TOAST_MAX_LINES))
                .max_width(px(TOAST_MAX_WIDTH)),
        )
}

/// Builds the dialog a manager's question opens.
fn question_dialog(state: &AppState, signals: &UiSignals) -> AnyElement {
    let open = signals.question_open.clone();
    let question = signals.question.clone();
    let sender = state.ui_sender.clone();
    let answer_signal = signals.answer_input.clone();

    panel()
        .overlay_in(Layer::Dialog, open, Placement::Cover, move || {
            let asked = question.get().map(|line| line.asked).unwrap_or_default();
            let give_up_sender = sender.clone();
            let give_up = dialog_button("Give up", font_size::SMALL).on_press(move || {
                if let Some(sender) = &give_up_sender {
                    let _ = sender.send(AppMessage::QuestionAnswer {
                        answer: String::new(),
                    });
                }
            });
            let answer_sender = sender.clone();
            let answer_input = answer_signal.clone();
            let answer = primary_dialog_button("Answer", font_size::SMALL).on_press(move || {
                let text = answer_input.get();
                if let Some(sender) = &answer_sender {
                    let _ = sender.send(AppMessage::QuestionAnswer {
                        answer: text.trim().to_string(),
                    });
                }
            });

            backdrop(
                column()
                    .width(px(QUESTION_WIDTH))
                    .padding(px(spacing::XXL))
                    .gap(Size {
                        width: spacing::MD,
                        height: spacing::MD,
                    })
                    .background(ColorToken::SURFACE)
                    .border(1.0)
                    .border_color(ColorToken::BORDER)
                    .corner_radius(radius::LG)
                    .child(
                        label("The manager is asking")
                            .text_size(font_size::HEADING)
                            .weight(FontWeight::BOLD),
                    )
                    .child(
                        scroll(
                            label(asked.clone())
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken::TEXT_MUTED),
                        )
                        .max_height(px(260.0))
                        .padding(px(spacing::SM))
                        .corner_radius(radius::MD)
                        .background(ColorToken("bg"))
                        .border(1.0)
                        .border_color(ColorToken::BORDER),
                    )
                    .child(
                        column()
                            .padding_xy(Size {
                                width: spacing::MD,
                                height: spacing::XS,
                            })
                            .corner_radius(radius::MD)
                            .background(ColorToken("bg"))
                            .border(1.0)
                            .border_color(ColorToken::BORDER)
                            .child(text_input(answer_signal.clone()).width(pct(100.0))),
                    )
                    .child(actions_row(give_up, answer)),
            )
        })
        .into_any()
}

/// Builds the confirmation dialog holding back a machine-changing action.
fn confirm_dialog(state: &AppState, signals: &UiSignals) -> AnyElement {
    let open = signals.confirm_open.clone();
    let message = signals.confirm_message.clone();
    let sender = state.ui_sender.clone();

    panel()
        .overlay_in(Layer::Dialog, open, Placement::Cover, move || {
            let message = message.get().unwrap_or_default();
            let cancel_sender = sender.clone();
            let cancel = dialog_button("Cancel", font_size::HEADING).on_press(move || {
                if let Some(sender) = &cancel_sender {
                    let _ = sender.send(AppMessage::ConfirmAnswer { accepted: false });
                }
            });
            let confirm_sender = sender.clone();
            let confirm =
                primary_dialog_button("Confirm", font_size::HEADING).on_press(move || {
                    if let Some(sender) = &confirm_sender {
                        let _ = sender.send(AppMessage::ConfirmAnswer { accepted: true });
                    }
                });
            backdrop(
                column()
                    .max_width(px(QUESTION_WIDTH))
                    .padding(px(spacing::XXL))
                    .gap(Size {
                        width: spacing::LG,
                        height: spacing::LG,
                    })
                    .background(ColorToken::SURFACE)
                    .border(1.0)
                    .border_color(ColorToken::BORDER)
                    .corner_radius(radius::LG)
                    .child(label(message.clone()).text_size(font_size::HEADING))
                    .child(actions_row(cancel, confirm)),
            )
        })
        .into_any()
}

/// Writes the exact question a confirmation asks, with the scope suffix.
///
/// The batch and manifest cases use `current_mode` because they carry no
/// scope of their own. A prune names the first five packages it would remove
/// and counts the rest.
pub fn confirm_message(action: &ConfirmAction, current_mode: PackageMode) -> String {
    let suffix = |mode: &PackageMode| match mode {
        PackageMode::User => " (User)",
        PackageMode::System => " (System)",
    };
    match action {
        ConfirmAction::Install(package, mode) => {
            format!("Install {}?{}", package.name, suffix(mode))
        }
        ConfirmAction::Update(package, mode) => {
            format!("Update {}?{}", package.name, suffix(mode))
        }
        ConfirmAction::UpdateAll(mode) => {
            format!("Update all packages?{}", suffix(mode))
        }
        ConfirmAction::UpdateEverythingIn {
            adapter_name, mode, ..
        } => format!(
            "Update everything {adapter_name} holds?{} It cannot update one package on its own.",
            suffix(mode)
        ),
        ConfirmAction::BatchInstall { count } => {
            format!("Install {count} packages?{}", suffix(&current_mode))
        }
        ConfirmAction::BatchUpdate { count } => {
            format!("Update {count} packages?{}", suffix(&current_mode))
        }
        ConfirmAction::RemoveInstalled { pkg, mode, .. } => {
            format!("Remove {}?{}", pkg.name, suffix(mode))
        }
        ConfirmAction::BatchRemoveInstalled { count } => {
            format!("Remove {count} packages?{}", suffix(&current_mode))
        }
        ConfirmAction::ApplyManifest { remove_names, .. } => {
            if remove_names.is_empty() {
                format!("Apply manifest?{}", suffix(&current_mode))
            } else {
                let preview = remove_names
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                let more = if remove_names.len() > 5 {
                    format!(" and {} more", remove_names.len() - 5)
                } else {
                    String::new()
                };
                format!(
                    "Apply manifest with prune?{} This will remove: {preview}{more}.",
                    suffix(&current_mode)
                )
            }
        }
        ConfirmAction::RemoveManifestEntry { name } => {
            format!("Remove {name} from manifest?")
        }
        ConfirmAction::ImportInstalledManifest => {
            "Replace the manifest with your currently installed packages?".to_string()
        }
    }
}

/// Builds the picker shown when a package exposes several runnable binaries.
fn run_picker(state: &AppState, signals: &UiSignals) -> AnyElement {
    let open = signals.run_picker_open.clone();
    let picker_signal = signals.run_picker.clone();
    let sender = state.ui_sender.clone();

    panel()
        .overlay_in(Layer::Dialog, open, Placement::Cover, move || {
            let picker = picker_signal.get().unwrap_or_default();
            let name = picker.package_name;
            let key = picker.package_key;
            let binaries = picker.binaries;
            let count = binaries.len();
            let mut list = column().width(pct(100.0)).gap(Size {
                width: spacing::XS,
                height: spacing::XS,
            });
            for path in &binaries {
                let label_text = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("")
                    .to_string();
                let pick_sender = sender.clone();
                let chosen = path.clone();
                let chosen_key = key.clone();
                list = list.child(choice_button(label_text.clone()).on_press(move || {
                    if let Some(sender) = &pick_sender {
                        let _ = sender.send(AppMessage::LaunchBinary {
                            path: chosen.clone(),
                            package_key: chosen_key.clone(),
                        });
                    }
                }));
            }
            backdrop(
                column()
                    .min_width(px(360.0))
                    .padding(px(spacing::XXL))
                    .gap(Size {
                        width: spacing::LG,
                        height: spacing::LG,
                    })
                    .background(ColorToken::SURFACE)
                    .border(1.0)
                    .border_color(ColorToken::BORDER)
                    .corner_radius(radius::LG)
                    .child(
                        label(format!("Run {name} — choose a binary"))
                            .text_size(font_size::HEADING),
                    )
                    .child(
                        label(format!("{count} executables found"))
                            .text_size(font_size::CAPTION)
                            .text_color(ColorToken::TEXT_MUTED),
                    )
                    .child(list)
                    .child(
                        row().justify_content(Justify::End).child(
                            primary_dialog_button("Cancel", font_size::HEADING)
                                .on_press(close_overlay(sender.clone(), EscapeTarget::RunPicker)),
                        ),
                    ),
            )
        })
        .into_any()
}

/// Builds the editor for one setting of the active adapter or a registry.
///
/// The control matches the field type carried in the mirror: Select offers
/// the manager's named alternatives, path fields offer a native picker whose
/// result is sent back through the message pump, Toggle offers a yes/no pair,
/// Number accepts integer text and Text accepts a single line.
fn settings_edit_modal(state: &AppState, signals: &UiSignals) -> AnyElement {
    let open = signals.settings_edit_open.clone();
    let edit_signal = signals.settings_edit.clone();
    let editor_input = signals.settings_edit_input.clone();
    let sender = state.ui_sender.clone();

    panel()
        .overlay_in(Layer::Dialog, open, Placement::Cover, move || {
            let edit = edit_signal.get().unwrap_or_default();
            let title = format!("Edit {}", edit.label);
            let input = editor_input.clone();
            let save_sender = sender.clone();
            let save_input = input.clone();
            let save = primary_dialog_button("Save", font_size::HEADING).on_press(move || {
                let value = save_input.get();
                if let Some(sender) = &save_sender {
                    let _ = sender.send(AppMessage::ApplySettingsEdit { value });
                }
            });
            let cancel = dialog_button("Cancel", font_size::HEADING)
                .on_press(close_overlay(sender.clone(), EscapeTarget::SettingsEdit));

            let mut body = column()
                .width(px(SETTINGS_EDIT_WIDTH))
                .padding(px(spacing::XXL))
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .background(ColorToken::SURFACE)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .corner_radius(radius::LG)
                .child(label(title).text_size(font_size::HEADING));

            let body = match edit.field_type {
                crate::core::config::ConfigFieldType::Select(options) => {
                    let mut choices = column().gap(Size {
                        width: spacing::XS,
                        height: spacing::XS,
                    });
                    for option in options {
                        let option_sender = sender.clone();
                        choices =
                            choices.child(choice_button(option.clone()).on_press(move || {
                                if let Some(sender) = &option_sender {
                                    let _ = sender.send(AppMessage::ApplySettingsEdit {
                                        value: option.clone(),
                                    });
                                }
                            }));
                    }
                    body.child(
                        label("Select a value, or press Escape to cancel.")
                            .text_size(font_size::CAPTION)
                            .text_color(ColorToken::TEXT_MUTED),
                    )
                    .child(choices)
                    .child(row().justify_content(Justify::End).child(cancel))
                }
                crate::core::config::ConfigFieldType::PathList
                | crate::core::config::ConfigFieldType::ExecutablePath => {
                    let pick_sender = sender.clone();
                    let folder = matches!(
                        edit.field_type,
                        crate::core::config::ConfigFieldType::PathList
                    );
                    body.child(
                        row()
                            .width(pct(100.0))
                            .align_items(Align::Center)
                            .gap(Size {
                                width: spacing::SM,
                                height: spacing::SM,
                            })
                            .child(input_box(input.clone()))
                            .child(
                                outlined_button(if folder {
                                    "Pick folder…"
                                } else {
                                    "Pick file…"
                                })
                                .padding_xy(Size {
                                    width: spacing::MD,
                                    height: spacing::XS,
                                })
                                .on_press(move || {
                                    if let Some(sender) = &pick_sender {
                                        let _ = sender.send(AppMessage::PickModalPath { folder });
                                    }
                                }),
                            ),
                    )
                    .child(actions_row(cancel, save))
                }
                crate::core::config::ConfigFieldType::Toggle => {
                    let mut choices = row().gap(Size {
                        width: spacing::SM,
                        height: spacing::SM,
                    });
                    for value in ["true", "false"] {
                        let value_sender = sender.clone();
                        choices =
                            choices.child(choice_button(value.to_string()).on_press(move || {
                                if let Some(sender) = &value_sender {
                                    let _ = sender.send(AppMessage::ApplySettingsEdit {
                                        value: value.to_string(),
                                    });
                                }
                            }));
                    }
                    body.child(choices).child(actions_row(cancel, save))
                }
                _ => body
                    .child(row().width(pct(100.0)).child(input_box(input.clone())))
                    .child(actions_row(cancel, save)),
            };
            backdrop(body)
        })
        .into_any()
}

/// Builds the twelve-field, three-flag editor for one manifest declaration.
fn manifest_edit_modal(state: &AppState, signals: &UiSignals) -> AnyElement {
    let open = signals.manifest_edit_open.clone();
    let edit_signal = signals.manifest_edit.clone();
    let sender = state.ui_sender.clone();

    panel()
        .overlay_in(Layer::Dialog, open, Placement::Cover, move || {
            let Some(edit) = edit_signal.get() else {
                return panel().into_any();
            };
            let build_commands = edit
                .build_commands_input
                .split(';')
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            let version = if edit.version_input.is_empty() {
                "*".to_string()
            } else {
                edit.version_input.clone()
            };
            let fields: [RwSignal<String>; 12] = std::array::from_fn(|index| {
                let value = [
                    &edit.name_input,
                    &version,
                    &edit.repo_input,
                    &edit.url_input,
                    &edit.github_input,
                    &edit.gitlab_input,
                    &edit.asset_pattern_input,
                    &edit.tag_pattern_input,
                    &build_commands,
                    &edit.build_dependencies_input,
                    &edit.install_patterns_input,
                    &edit.profile_input,
                ][index]
                    .clone();
                RwSignal::new(value)
            });
            let flags: [RwSignal<bool>; 3] = std::array::from_fn(|index| {
                RwSignal::new([edit.include_prerelease, edit.pinned, edit.binary_only][index])
            });
            backdrop(crate::views::manifest::manifest_edit_form(
                &edit, &fields, &flags, &sender,
            ))
            .into_any()
        })
        .into_any()
}

/// Lays out a pair of dialog buttons, cancel first and the action last.
fn actions_row(cancel: impl IntoElement, action: impl IntoElement) -> impl IntoElement {
    row()
        .justify_content(Justify::End)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(cancel)
        .child(action)
}

/// Centres one dialog card over a dimmed, full-window backdrop.
fn backdrop(card: impl IntoElement) -> impl IntoElement {
    column()
        .width(pct(100.0))
        .height(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::Center)
        .background(ColorToken::BACKDROP)
        .child(card)
}

/// Returns a handler that dismisses one overlay through the message pump.
fn close_overlay(sender: Option<UiSender<AppMessage>>, item: EscapeTarget) -> impl FnMut() {
    move || {
        if let Some(sender) = &sender {
            let _ = sender.send(AppMessage::DismissEscape { item });
        }
    }
}

#[cfg(test)]
mod tests {
    //! The overlay constants, colors, order and confirmation strings.

    use super::*;
    use crate::core::package::Package;

    /// Builds a package with just a name, for confirmations naming one.
    fn package(name: &str) -> Package {
        Package {
            id: name.to_string(),
            name: name.to_string(),
            version: "1.0".into(),
            adapter_id: "soar".into(),
            description: None,
            size: None,
            homepage: None,
            license: None,
            installed: false,
            update_available: false,
            category: None,
            tags: Vec::new(),
            icon_url: None,
        }
    }

    /// The toast layer keeps its exact size and timing constants.
    #[test]
    fn toast_constants_match_the_spec() {
        assert_eq!(TOAST_MAX_WIDTH, 420.0);
        assert_eq!(TOAST_PADDING_H, 16.0);
        assert_eq!(TOAST_PADDING_V, 8.0);
        assert_eq!(TOAST_RADIUS, 6.0);
        assert_eq!(TOAST_TEXT_SIZE, 13.0);
        assert_eq!(TOAST_MAX_LINES, 4);
        assert_eq!(TOAST_GAP, 8.0);
        assert_eq!(TOAST_MARGIN, 20.0);
        assert_eq!(TOAST_BACKGROUND_ALPHA, 0.15);
        assert_eq!(TOAST_BORDER_ALPHA, 0.3);
        assert_eq!(crate::app::TOAST_DURATION.as_secs(), 5);
    }

    /// Each level tints the background at 0.15 and the border at 0.3.
    #[test]
    fn toast_colors_use_the_level_tints() {
        let theme = crate::app::AppTheme::Light;
        for level in [ToastLevel::Success, ToastLevel::Error, ToastLevel::Info] {
            let (background, border) = toast_colors(level, theme);
            assert_eq!(background.a, 38);
            assert_eq!(border.a, 77);
        }
        let (success, _) = toast_colors(ToastLevel::Success, theme);
        let (error, _) = toast_colors(ToastLevel::Error, theme);
        let (info, _) = toast_colors(ToastLevel::Info, theme);
        assert_ne!(success, error);
        assert_ne!(success, info);
        assert_ne!(error, info);
    }

    /// The root mounts the overlays in their fixed stacking order.
    #[test]
    fn overlays_mount_in_the_fixed_order() {
        assert_eq!(
            overlay_order(),
            [
                "toasts",
                "question",
                "confirm",
                "run_picker",
                "settings_edit",
                "manifest_edit",
            ]
        );
        assert!(!overlay_order().contains(&"output_log"));
    }

    /// Single-package confirmations carry the mode suffix.
    #[test]
    fn confirm_messages_name_the_package_and_scope() {
        let demo = package("demo");
        assert_eq!(
            confirm_message(
                &ConfirmAction::Install(demo.clone(), PackageMode::User),
                PackageMode::User
            ),
            "Install demo? (User)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::Update(demo.clone(), PackageMode::System),
                PackageMode::User
            ),
            "Update demo? (System)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::RemoveInstalled {
                    pkg: demo,
                    unique_key: "soar:demo@1".into(),
                    mode: PackageMode::System,
                },
                PackageMode::User
            ),
            "Remove demo? (System)"
        );
    }

    /// Bulk and manager-wide confirmations use the current scope.
    #[test]
    fn confirm_messages_cover_bulk_and_manager_actions() {
        assert_eq!(
            confirm_message(
                &ConfirmAction::UpdateAll(PackageMode::User),
                PackageMode::System
            ),
            "Update all packages? (User)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::BatchInstall { count: 3 },
                PackageMode::System
            ),
            "Install 3 packages? (System)"
        );
        assert_eq!(
            confirm_message(&ConfirmAction::BatchUpdate { count: 4 }, PackageMode::User),
            "Update 4 packages? (User)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::BatchRemoveInstalled { count: 5 },
                PackageMode::User
            ),
            "Remove 5 packages? (User)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::UpdateEverythingIn {
                    adapter_id: "soar".into(),
                    adapter_name: "Soar".into(),
                    mode: PackageMode::User,
                },
                PackageMode::System
            ),
            "Update everything Soar holds? (User) It cannot update one package on its own."
        );
    }

    /// Manifest confirmations preview five removals and count the rest.
    #[test]
    fn confirm_messages_cover_manifest_actions() {
        assert_eq!(
            confirm_message(
                &ConfirmAction::ApplyManifest {
                    prune: false,
                    remove_names: Vec::new(),
                },
                PackageMode::User
            ),
            "Apply manifest? (User)"
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::ApplyManifest {
                    prune: true,
                    remove_names: vec![
                        "one".into(),
                        "two".into(),
                        "three".into(),
                        "four".into(),
                        "five".into(),
                        "six".into(),
                        "seven".into(),
                    ],
                },
                PackageMode::System
            ),
            "Apply manifest with prune? (System) This will remove: one, two, three, four, five and 2 more."
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::ApplyManifest {
                    prune: true,
                    remove_names: vec!["one".into(), "two".into()],
                },
                PackageMode::User
            ),
            "Apply manifest with prune? (User) This will remove: one, two."
        );
        assert_eq!(
            confirm_message(
                &ConfirmAction::RemoveManifestEntry {
                    name: "demo".into()
                },
                PackageMode::User
            ),
            "Remove demo from manifest?"
        );
        assert_eq!(
            confirm_message(&ConfirmAction::ImportInstalledManifest, PackageMode::User),
            "Replace the manifest with your currently installed packages?"
        );
    }

    /// Building the whole overlay stack from an empty state stays inert.
    #[test]
    fn view_builds_from_an_empty_state() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = view(&state, &signals);
    }
}

/// Wraps a settings edit's text input in its bordered field box.
fn input_box(input: RwSignal<String>) -> Element<Panel> {
    column()
        .grow(1.0)
        .min_width(px(0.0))
        .padding_xy(Size {
            width: spacing::MD,
            height: 10.0,
        })
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(text_input(input).width(pct(100.0)))
}
