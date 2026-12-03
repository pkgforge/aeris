//! The Installed page: the packages already on this machine and the actions
//! that can be taken on them.
//!
//! The view reads the application state and the mirrors the shell keeps. It
//! never calls a manager: each button sends an [`AppMessage`] through the
//! sender carried in the state, and the message pump applies it. Every value
//! that can change after the element tree is built is read from a mirror
//! inside a binding, so one write repaints only the cards that show it.

use smudge::core::channel::UiSender;
use smudge::core::element::AnyElement;
use smudge::core::reactive::{Memo, RwSignal};
use smudge::image::load_svg_bytes;
use smudge::prelude::*;
use smudge::widgets::virtual_list_keyed;
use std::rc::Rc;

use crate::app::{AppMessage, AppState, EscapeTarget, InstalledLine, UiSignals};
use crate::assets::CHECK_ICON;
use crate::components::button::{outlined_button, sized_button, toolbar_button};
use crate::components::list::{CARD_ESTIMATE, spaced_row};
use crate::components::shown::shown;
use crate::core::privilege::PackageMode;
use crate::styles::{font_size, radius, spacing};
use crate::views::browse::{format_bytes_pub, reactive_icon};

/// Builds the Installed page from the state and its signal mirrors.
///
/// The header stays put and names the scope while the list below it scrolls.
/// The Refresh button asks for the installed list; the first load is driven
/// by the dashboard auto-load message. The floating removal bar appears only
/// while at least one unique key is selected.
pub fn render_installed(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let entries = signals.installed_entries.clone();
    let selection = signals.installed_selection.clone();
    let loading = signals.installed_loading.clone();
    let loaded = signals.installed_loaded.clone();
    let error = signals.installed_error.clone();
    let mode = signals.current_mode.clone();
    let subtitle_mode = mode.clone();
    let scope_note = signals.installed_scope_note.clone();
    let syncing = signals.syncing.clone();
    let sync_sender = state.ui_sender.clone();

    let mut title_block = column()
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(
            label(move || match mode.get() {
                PackageMode::User => "Installed Packages (User)".to_string(),
                PackageMode::System => "Installed Packages (System)".to_string(),
            })
            .text_size(font_size::TITLE)
            .weight(FontWeight::SEMI_BOLD),
        )
        .child(
            label(move || match subtitle_mode.get() {
                PackageMode::User => "Packages installed in your user profile.".to_string(),
                PackageMode::System => "Packages installed system wide.".to_string(),
            })
            .text_size(font_size::SMALL)
            .text_color(ColorToken::TEXT_MUTED),
        );

    let note_when = scope_note.clone();
    title_block = title_block.child(shown(
        move || note_when.get().is_some(),
        move || {
            let note_text = scope_note.clone();
            label(move || note_text.get().unwrap_or_default())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED)
        },
    ));

    let load_sender = state.ui_sender.clone();
    let sync_label_signal = syncing.clone();
    let header = row()
        .align_items(Align::Start)
        .justify_content(Justify::SpaceBetween)
        .width(pct(100.0))
        .child(title_block)
        .child(
            row()
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    toolbar_button(move || {
                        if sync_label_signal.get() {
                            "Syncing...".to_string()
                        } else {
                            "Sync".to_string()
                        }
                    })
                    .on_press(move || {
                        if let Some(sender) = &sync_sender {
                            let _ = sender.send(AppMessage::SyncRepos);
                        }
                    }),
                )
                .child(toolbar_button("Refresh").on_press(move || {
                    if let Some(sender) = &load_sender {
                        let _ = sender.send(AppMessage::RefreshInstalled);
                    }
                })),
        );

    let results = render_results(state, signals, &entries, &loading, &loaded, &error);
    let mut body = column()
        .grow(1.0)
        .min_height(px(0.0))
        .width(pct(100.0))
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(header)
        .child(results);

    let selection_when = selection.clone();
    let bar_selection = selection.clone();
    let bar_sender = state.ui_sender.clone();
    body = body.child(
        shown(move || !selection_when.get().is_empty(), {
            move || installed_action_bar(bar_selection.clone(), bar_sender.clone())
        })
        .column(),
    );

    column()
        .grow(1.0)
        .min_height(px(0.0))
        .min_width(px(0.0))
        .width(pct(100.0))
        .padding(px(spacing::XL))
        .child(body)
        .into_any()
}

/// Builds the results region, switching between loading, error, empty and
/// list states as the mirrors report them.
fn render_results(
    state: &AppState,
    signals: &UiSignals,
    entries: &RwSignal<Rc<[InstalledLine]>>,
    loading: &RwSignal<bool>,
    loaded: &RwSignal<bool>,
    error: &RwSignal<Option<String>>,
) -> AnyElement {
    let lines = entries.clone();
    let load_shown = loading.clone();
    let first_load_grow = entries.clone();
    let first_load_loading = loading.clone();
    let first_load = shown(
        move || load_shown.get() && lines.get().is_empty(),
        || {
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label("Loading installed packages...").text_size(font_size::BODY))
        },
    )
    .column()
    .grow(move || {
        if first_load_loading.get() && first_load_grow.get().is_empty() {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    let error_when = error.clone();
    let failed_loading = loading.clone();
    let failed_grow = error.clone();
    let failed_load_grow = loading.clone();
    let failed = shown(
        move || !failed_loading.get() && error_when.get().is_some(),
        {
            let error_text = error.clone();
            move || {
                column()
                    .width(pct(100.0))
                    .height(pct(100.0))
                    .align_items(Align::Center)
                    .justify_content(Justify::Center)
                    .child(
                        label({
                            let error_text = error_text.clone();
                            move || {
                                format!("Failed to load: {}", error_text.get().unwrap_or_default())
                            }
                        })
                        .text_size(font_size::BODY),
                    )
            }
        },
    )
    .column()
    .grow(move || {
        if !failed_load_grow.get() && failed_grow.get().is_some() {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    let empty_lines = entries.clone();
    let empty_loading = loading.clone();
    let was_loaded = loaded.clone();
    let empty_grow = entries.clone();
    let empty_load_grow = loading.clone();
    let empty_error_when = error.clone();
    let empty_error_grow = error.clone();
    let empty = shown(
        move || {
            !empty_loading.get() && empty_error_when.get().is_none() && empty_lines.get().is_empty()
        },
        move || {
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(
                    label({
                        let was_loaded = was_loaded.clone();
                        move || {
                            if was_loaded.get() {
                                "No packages installed".to_string()
                            } else {
                                "Loading...".to_string()
                            }
                        }
                    })
                    .text_size(font_size::BODY),
                )
        },
    )
    .column()
    .grow(move || {
        if !empty_load_grow.get() && empty_error_grow.get().is_none() && empty_grow.get().is_empty()
        {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    let list_loading = loading.clone();
    let list_error = error.clone();
    let list_entries = entries.clone();
    let cards_grow = entries.clone();
    let cards_load_grow = loading.clone();
    let cards_error_grow = error.clone();
    let cards = shown(
        move || !list_loading.get() && list_error.get().is_none() && !list_entries.get().is_empty(),
        {
            let sender = state.ui_sender.clone();
            let selection = signals.installed_selection.clone();
            let output_open = signals.output_open.clone();
            let output_lines = signals.output_lines.clone();
            let icon_path_entry = entries.clone();
            move || {
                let all_entries = icon_path_entry.clone();
                let rows_entries = icon_path_entry.clone();
                virtual_list_keyed(
                    move || all_entries.get(),
                    |line: &InstalledLine| line.unique_key.clone(),
                    CARD_ESTIMATE,
                    {
                        let sender = sender.clone();
                        let selection = selection.clone();
                        let output_open = output_open.clone();
                        let output_lines = output_lines.clone();
                        move |line: &InstalledLine| {
                            spaced_row(installed_card(
                                line,
                                row_entry(&rows_entries, &line.unique_key),
                                selection.clone(),
                                output_open.clone(),
                                output_lines.clone(),
                                sender.clone(),
                            ))
                        }
                    },
                )
                .grow(1.0)
                .min_height(px(0.0))
            }
        },
    )
    .column()
    .grow(move || {
        if !cards_load_grow.get()
            && cards_error_grow.get().is_none()
            && !cards_grow.get().is_empty()
        {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    column()
        .width(pct(100.0))
        .grow(1.0)
        .min_height(px(0.0))
        .child(first_load)
        .child(failed)
        .child(empty)
        .child(cards)
        .into_any()
}

/// Builds the floating bar shown while installed entries are selected.
///
/// The counts are read from the selection mirror inside bindings so adding or
/// removing a selection repaints the bar. The confirm message carries no
/// count: the pump builds the action from the selection as it stands when the
/// button is pressed.
fn installed_action_bar(
    selection: RwSignal<Vec<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let remove_sender = sender.clone();
    let clear_sender = sender;
    let count_label = selection.clone();
    let remove_count = selection;
    row()
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::SM,
        })
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .child(
            label(move || format!("{} selected", count_label.get().len()))
                .text_size(font_size::BODY),
        )
        .child(
            row()
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    panel()
                        .padding_xy(Size {
                            width: 14.0,
                            height: spacing::XS,
                        })
                        .corner_radius(radius::MD)
                        .background(ColorToken::SURFACE)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &clear_sender {
                                let _ = sender.send(AppMessage::DismissEscape {
                                    item: EscapeTarget::InstalledSelection,
                                });
                            }
                        })
                        .child(label("Clear").text_size(font_size::SMALL)),
                )
                .child(
                    panel()
                        .padding_xy(Size {
                            width: 14.0,
                            height: spacing::XS,
                        })
                        .corner_radius(radius::MD)
                        .background(ColorToken("danger"))
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &remove_sender {
                                let _ = sender.send(AppMessage::ConfirmInstalledBatchRemove);
                            }
                        })
                        .child(
                            label(move || format!("Remove {}", remove_count.get().len()))
                                .text_size(font_size::SMALL)
                                .text_color(Color::WHITE),
                        ),
                ),
        )
        .into_any()
}

/// Builds one installed card from a signal line, with its reactive selection,
/// status and output panel.
///
/// A card can change after the page is built, so the checkbox, progress label,
/// status pill and Run/Stop visibility read their mirrors inside bindings. The
/// buttons send messages for the app to apply rather than calling a manager
/// here.
fn installed_card(
    line: &InstalledLine,
    entry: Memo<Option<InstalledLine>>,
    selection: RwSignal<Vec<String>>,
    output_open: RwSignal<Option<String>>,
    output_lines: RwSignal<Vec<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let unique_key = line.unique_key.clone();
    let progress_key = crate::core::adapter::progress_key(&line.adapter_id, &line.package_id);
    if let Some(sender) = &sender {
        let _ = sender.send(AppMessage::WantIcons {
            packages: vec![(line.adapter_id.clone(), line.name.clone())],
        });
    }

    let tick_key = unique_key.clone();
    let tick_signal = selection.clone();
    let tick_sender = sender.clone();
    let check_signal = selection.clone();
    let check_key = unique_key.clone();
    let bg_signal = tick_signal.clone();
    let bg_key = tick_key.clone();
    let border_signal = tick_signal.clone();
    let border_key = tick_key.clone();
    let tick = panel()
        .width(px(18.0))
        .height(px(18.0))
        .corner_radius(radius::SM)
        .border(1.0)
        .background(move || {
            if bg_signal.get().contains(&bg_key) {
                smudge::core::theme::ColorValue::from(ColorToken::ACCENT)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::SURFACE)
            }
        })
        .border_color(move || {
            if border_signal.get().contains(&border_key) {
                smudge::core::theme::ColorValue::from(ColorToken::ACCENT)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::BORDER)
            }
        })
        .cursor(Cursor::Pointer)
        .align_items(Align::Center)
        .justify_content(Justify::Center)
        .on_press(move || {
            if let Some(sender) = &tick_sender {
                let _ = sender.send(AppMessage::ToggleInstalledSelection {
                    key: tick_key.clone(),
                });
            }
        })
        .child(
            shown(
                move || check_signal.get().contains(&check_key),
                || {
                    image(load_svg_bytes(CHECK_ICON, 12.0))
                        .width(px(12.0))
                        .height(px(12.0))
                },
            )
            .column(),
        );

    let icon_entry = entry.clone();
    let icon = reactive_icon(move || icon_entry.get().and_then(|entry| entry.icon_path.clone()));

    let mut header = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .min_width(px(0.0))
        .child(icon)
        .child(
            label(line.name.clone())
                .text_size(font_size::HEADING)
                .min_width(px(0.0))
                .max_lines(Some(1)),
        );

    if !line.version.is_empty() {
        header = header.child(
            panel()
                .shrink(0.0)
                .padding_xy(Size {
                    width: spacing::XS,
                    height: spacing::XXXS,
                })
                .corner_radius(radius::SM)
                .background(ColorToken::SURFACE)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .child(label(line.version.clone()).text_size(font_size::CAPTION)),
        );
    }

    header = header.child(crate::views::browse::adapter_badge(&line.adapter_id));

    if !line.is_healthy {
        header = header.child(
            panel()
                .padding_xy(Size {
                    width: spacing::XS,
                    height: spacing::XXXS,
                })
                .corner_radius(radius::SM)
                .background(ColorToken::ERROR)
                .child(label("partial install").text_size(font_size::BADGE)),
        );
    }

    let mut info_row = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .min_width(px(0.0));

    if line.install_size > 0 {
        info_row = info_row.child(
            label(format!("Size: {}", format_bytes_pub(line.install_size)))
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }
    if let Some(path) = &line.install_path {
        info_row = info_row.child(
            label(path.clone())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED)
                .min_width(px(0.0))
                .max_lines(Some(1)),
        );
    }
    if let Some(profile) = &line.profile {
        info_row = info_row.child(
            label(format!("Profile: {profile}"))
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }
    if line.pinned {
        info_row = info_row.child(
            panel()
                .padding_xy(Size {
                    width: spacing::XS,
                    height: spacing::XXXS,
                })
                .corner_radius(radius::SM)
                .background(ColorToken::ACCENT)
                .child(label("Pinned").text_size(font_size::BADGE)),
        );
    }

    let progress_entry = entry.clone();
    let mut left = column()
        .grow(1.0)
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(header);
    let description_entry = entry.clone();
    let description_hidden = entry.clone();
    let description = label(move || {
        description_entry
            .get()
            .and_then(|entry| entry.description.clone())
            .unwrap_or_default()
    })
    .text_size(font_size::SMALL)
    .text_color(ColorToken::TEXT_MUTED)
    .max_lines(Some(1))
    .hidden(move || {
        description_hidden
            .get()
            .is_none_or(|entry| entry.description.is_none())
    });
    left = left.child(description);
    left = left.child(info_row).child(shown(
        {
            let progress_entry = progress_entry.clone();
            move || {
                progress_entry
                    .get()
                    .is_some_and(|entry| entry.progress.is_some())
            }
        },
        {
            let progress_entry = progress_entry.clone();
            move || {
                let width_entry = progress_entry.clone();
                panel()
                    .width(pct(100.0))
                    .height(px(4.0))
                    .corner_radius(radius::SM)
                    .background(ColorToken::BORDER)
                    .child(
                        panel()
                            .height(px(4.0))
                            .corner_radius(radius::SM)
                            .background(ColorToken::ACCENT)
                            .width(move || {
                                let fraction = width_entry
                                    .get()
                                    .and_then(|entry| entry.progress)
                                    .unwrap_or(0.0);
                                pct(fraction * 100.0)
                            }),
                    )
            }
        },
    ));

    let mut buttons = row().shrink(0.0).align_items(Align::Center).gap(Size {
        width: spacing::XS,
        height: spacing::XS,
    });

    if line.can_run {
        let run_sender = sender.clone();
        let run_package = line.installed.clone();
        buttons = buttons.child(
            sized_button("Run", font_size::SMALL)
                .padding_xy(Size {
                    width: 14.0,
                    height: spacing::XXS,
                })
                .corner_radius(radius::MD)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .background(ColorToken::SURFACE)
                .on_press(move || {
                    if let Some(sender) = &run_sender {
                        let _ = sender.send(AppMessage::RunInstalled {
                            package: run_package.clone(),
                        });
                    }
                }),
        );

        let running_entry = entry.clone();
        let running_key = unique_key.clone();
        let stop_sender = sender.clone();
        buttons = buttons.child(shown(
            {
                let running_entry = running_entry.clone();
                move || {
                    running_entry
                        .get()
                        .is_some_and(|entry| entry.running_count > 0)
                }
            },
            move || {
                let label_entry = running_entry.clone();
                let stop_sender = stop_sender.clone();
                let running_key = running_key.clone();
                sized_button(
                    move || {
                        let count = label_entry
                            .get()
                            .map(|entry| entry.running_count)
                            .unwrap_or(0);
                        if count > 1 {
                            format!("Stop ({count})")
                        } else {
                            "Stop".to_string()
                        }
                    },
                    font_size::SMALL,
                )
                .padding_xy(Size {
                    width: 14.0,
                    height: spacing::XXS,
                })
                .corner_radius(radius::MD)
                .border(0.0)
                .background(ColorToken("warning"))
                .style_children(|style| {
                    style.paint.text_color = Some(Color::WHITE.into());
                })
                .on_press(move || {
                    if let Some(sender) = &stop_sender {
                        let _ = sender.send(AppMessage::StopRunning {
                            key: running_key.clone(),
                        });
                    }
                })
            },
        ));
    }

    if line.show_update {
        let update_entry = entry.clone();
        let update_sender = sender.clone();
        let update_package = line.installed.package.clone();
        buttons = buttons.child(shown(
            {
                let update_entry = update_entry.clone();
                move || !update_entry.get().is_some_and(|entry| entry.updating)
            },
            move || {
                let update_sender = update_sender.clone();
                let update_package = update_package.clone();
                outlined_button("Check for update")
                    .padding_xy(Size {
                        width: 14.0,
                        height: spacing::XXS,
                    })
                    .corner_radius(radius::MD)
                    .border(1.0)
                    .border_color(ColorToken::BORDER)
                    .background(ColorToken::SURFACE)
                    .on_press(move || {
                        if let Some(sender) = &update_sender {
                            let _ = sender.send(AppMessage::ConfirmInstalledUpdate {
                                package: update_package.clone(),
                            });
                        }
                    })
            },
        ));
        let pill_entry = entry.clone();
        let status_label_entry = entry.clone();
        let pill_sender = sender.clone();
        let pill_output = output_open.clone();
        let pill_lines = output_lines.clone();
        let pill_key_str = progress_key.clone();
        buttons = buttons.child(shown(
            {
                let pill_entry = pill_entry.clone();
                move || pill_entry.get().is_some_and(|entry| entry.updating)
            },
            move || {
                let status_entry = status_label_entry.clone();
                let has_lines = pill_lines.clone();
                panel().child(crate::views::output::status_pill_reactive(
                    pill_sender.clone(),
                    pill_output.clone(),
                    move || !has_lines.get().is_empty(),
                    &pill_key_str,
                    move || status_text_from(&status_entry),
                ))
            },
        ));
    }

    let remove_entry = entry.clone();
    let remove_sender = sender.clone();
    let remove_package = line.installed.package.clone();
    let remove_unique_key = unique_key.clone();
    buttons = buttons.child(shown(
        {
            let remove_entry = remove_entry.clone();
            move || !remove_entry.get().is_some_and(|entry| entry.removing)
        },
        move || {
            let remove_sender = remove_sender.clone();
            let remove_package = remove_package.clone();
            let remove_unique_key = remove_unique_key.clone();
            sized_button("Remove", font_size::SMALL)
                .padding_xy(Size {
                    width: 14.0,
                    height: spacing::XXS,
                })
                .corner_radius(radius::MD)
                .border(0.0)
                .background(ColorToken("danger"))
                .style_children(|style| {
                    style.paint.text_color = Some(Color::WHITE.into());
                })
                .on_press(move || {
                    if let Some(sender) = &remove_sender {
                        let _ = sender.send(AppMessage::ConfirmRemoveInstalled {
                            package: remove_package.clone(),
                            unique_key: remove_unique_key.clone(),
                        });
                    }
                })
        },
    ));
    let removing_entry = entry.clone();
    let status_entry = entry.clone();
    let remove_sender_for_pill = sender.clone();
    let remove_output = output_open.clone();
    let remove_lines = output_lines.clone();
    let remove_progress_key = progress_key.clone();
    buttons = buttons.child(shown(
        {
            let removing_entry = removing_entry.clone();
            move || removing_entry.get().is_some_and(|entry| entry.removing)
        },
        move || {
            let status_entry = status_entry.clone();
            let has_lines = remove_lines.clone();
            panel().child(crate::views::output::status_pill_reactive(
                remove_sender_for_pill.clone(),
                remove_output.clone(),
                move || !has_lines.get().is_empty(),
                &remove_progress_key,
                move || status_text_from(&status_entry),
            ))
        },
    ));

    let card_bg_signal = selection.clone();
    let card_bg_key = unique_key.clone();
    let card_border_signal = selection.clone();
    let card_border_key = unique_key.clone();
    let card_toggle_sender = sender.clone();
    let card_toggle_key = unique_key.clone();
    let card = panel()
        .width(pct(100.0))
        .min_width(px(0.0))
        .padding(px(spacing::MD))
        .corner_radius(radius::MD)
        .background(move || {
            if card_bg_signal.get().contains(&card_bg_key) {
                smudge::core::theme::ColorValue::from(ColorToken::SURFACE_SELECTED)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::SURFACE)
            }
        })
        .border(1.0)
        .border_color(move || {
            if card_border_signal.get().contains(&card_border_key) {
                smudge::core::theme::ColorValue::from(ColorToken("primary_soft"))
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::BORDER)
            }
        })
        .cursor(Cursor::Pointer)
        .on_press(move || {
            if let Some(sender) = &card_toggle_sender {
                let _ = sender.send(AppMessage::ToggleInstalledSelection {
                    key: card_toggle_key.clone(),
                });
            }
        })
        .child(
            row()
                .width(pct(100.0))
                .align_items(Align::Center)
                .gap(Size {
                    width: spacing::MD,
                    height: spacing::MD,
                })
                .child(tick)
                .child(left)
                .child(buttons),
        );

    let titled = format!("{} · {}", line.adapter_id, line.name);
    column()
        .width(pct(100.0))
        .child(card)
        .child(crate::views::output::render_output_log_owned(
            sender,
            output_open,
            output_lines,
            &progress_key,
            &titled,
        ))
        .into_any()
}

/// Follows the entry whose unique key is `key`, so a card's bindings read
/// its own line instead of searching the whole list each time.
fn row_entry(entries: &RwSignal<Rc<[InstalledLine]>>, key: &str) -> Memo<Option<InstalledLine>> {
    let entries = entries.clone();
    let key = key.to_string();
    Memo::new(move || {
        entries.with(|lines| lines.iter().find(|line| line.unique_key == key).cloned())
    })
}

/// Reads the status label of one installed entry.
fn status_text_from(entry: &Memo<Option<InstalledLine>>) -> String {
    entry.get().map(|entry| entry.status).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    //! Tests for the Installed page's unique-key selection and run/stop wiring.

    use super::*;
    use crate::core::package::InstalledPackage;
    use std::sync::Arc;

    use crate::core::adapter::{Adapter, AdapterInfo};
    use crate::core::adapter_manager::AdapterManager;
    use crate::core::capabilities::Capabilities;
    use crate::core::privilege::PackageMode;

    /// An adapter carrying only an identity and its capabilities.
    struct StubAdapter(AdapterInfo);

    #[async_trait::async_trait]
    impl Adapter for StubAdapter {
        fn info(&self) -> &AdapterInfo {
            &self.0
        }

        fn capabilities(&self) -> &Capabilities {
            &self.0.capabilities
        }

        async fn search(
            &self,
            _: &str,
            _: Option<usize>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::Package>> {
            Ok(Vec::new())
        }

        async fn install(
            &self,
            _: &[crate::core::package::Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>> {
            Ok(Vec::new())
        }

        async fn remove(
            &self,
            _: &[crate::core::package::Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<()> {
            Ok(())
        }

        async fn update(
            &self,
            _: &[crate::core::package::Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>> {
            Ok(Vec::new())
        }

        async fn list_installed(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstalledPackage>> {
            Ok(Vec::new())
        }

        async fn list_updates(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::Update>> {
            Ok(Vec::new())
        }
    }

    /// Builds an adapter identity with the requested capability flags.
    fn stub_info(id: &str, can_run: bool) -> AdapterInfo {
        let mut capabilities = Capabilities::default();
        capabilities.can_run = can_run;
        capabilities.can_remove = true;
        capabilities.can_list = true;
        AdapterInfo {
            id: id.into(),
            name: id.into(),
            version: "1.0".into(),
            manifest_version: "1".into(),
            capabilities,
            enabled: true,
            is_builtin: false,
            plugin_path: None,
            description: String::new(),
            icon: None,
        }
    }

    /// Builds an installed entry with a known name, version and adapter.
    fn installed(name: &str, version: &str, adapter_id: &str) -> InstalledPackage {
        InstalledPackage {
            package: crate::core::package::Package {
                id: name.into(),
                name: name.into(),
                version: version.into(),
                adapter_id: adapter_id.into(),
                description: None,
                size: None,
                homepage: None,
                license: None,
                installed: true,
                update_available: false,
                category: None,
                tags: Vec::new(),
                icon_url: None,
            },
            installed_at: "today".into(),
            install_size: 0,
            install_path: Some("/tmp/demo".into()),
            pinned: false,
            auto_installed: false,
            is_healthy: true,
            profile: None,
        }
    }

    /// Registers one adapter with the requested run capability.
    fn state_with(adapter_id: &str, can_run: bool) -> AppState {
        let mut state = AppState::default();
        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info(adapter_id, can_run))));
        state
    }

    /// Two entries of the same package with different versions get distinct keys.
    #[test]
    fn selection_uses_unique_keys_not_just_names() {
        let old = installed("demo", "1.0", "soar");
        let new = installed("demo", "2.0", "soar");
        assert_ne!(old.unique_key(), new.unique_key());

        let mut state = state_with("soar", true);
        state.installed_state.packages = vec![old.clone(), new.clone()];
        crate::app::apply(
            &mut state,
            AppMessage::ToggleInstalledSelection {
                key: old.unique_key(),
            },
        );
        assert!(state.installed_state.selected.contains(&old.unique_key()));
        assert!(!state.installed_state.selected.contains(&new.unique_key()));

        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert_eq!(signals.installed_selection.get(), vec![old.unique_key()]);
        let lines = signals.installed_entries.get();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].unique_key, old.unique_key());
        assert_eq!(lines[1].unique_key, new.unique_key());
    }

    /// A second toggle of the same unique key clears the selection.
    #[test]
    fn toggling_the_same_unique_key_twice_clears_it() {
        let mut state = state_with("soar", true);
        let package = installed("demo", "1.0", "soar");
        let key = package.unique_key();
        crate::app::apply(
            &mut state,
            AppMessage::ToggleInstalledSelection { key: key.clone() },
        );
        assert!(state.installed_state.selected.contains(&key));
        crate::app::apply(
            &mut state,
            AppMessage::ToggleInstalledSelection { key: key.clone() },
        );
        assert!(state.installed_state.selected.is_empty());
    }

    /// The Run and Stop messages reach the message pump with the right keys.
    #[test]
    fn run_and_stop_messages_reach_the_pump() {
        let mut state = state_with("soar", true);
        let package = installed("demo", "1.0", "soar");
        let key = package.unique_key();
        state.installed_state.packages = vec![package];
        state.running_processes.insert(key.clone(), Vec::new());
        let signals = UiSignals::from_state(&state);
        let lines = signals.installed_entries.get();
        assert!(lines[0].can_run);
        assert_eq!(lines[0].running_count, 0);
        assert_eq!(lines[0].unique_key, key);

        crate::app::apply(&mut state, AppMessage::StopRunning { key: key.clone() });
        assert!(!state.running_processes.contains_key(&key));
    }

    /// A card's entry follows the list when its line changes after mount.
    #[test]
    fn a_row_entry_follows_its_line() {
        let mut state = state_with("soar", true);
        let package = installed("demo", "1.0", "soar");
        let key = package.unique_key();
        state.installed_state.packages = vec![package];
        let signals = UiSignals::from_state(&state);
        let entry = row_entry(&signals.installed_entries, &key);
        assert_eq!(entry.get().map(|line| line.running_count), Some(0));

        let mut lines = signals.installed_entries.get().to_vec();
        lines[0].running_count = 2;
        signals.installed_entries.set(lines.into());
        assert_eq!(entry.get().map(|line| line.running_count), Some(2));
    }

    /// Run-button visibility follows the manager's can_run capability.
    #[test]
    fn run_visibility_follows_can_run_capability() {
        let capable = state_with("runnable", true);
        let incapable = state_with("static", false);
        let package = installed("demo", "1.0", "runnable");
        let mut capable = capable;
        capable.installed_state.packages = vec![package.clone()];
        let mut incapable = incapable;
        incapable.installed_state.packages = vec![package];

        let capable_lines = UiSignals::from_state(&capable).installed_entries.get();
        let incapable_lines = UiSignals::from_state(&incapable).installed_entries.get();
        assert!(capable_lines[0].can_run);
        assert!(!incapable_lines[0].can_run);
    }

    /// The confirm messages open the right confirmation actions.
    #[test]
    fn confirm_messages_open_the_right_actions() {
        let mut state = state_with("soar", true);
        let package = installed("demo", "1.0", "soar");
        let key = package.unique_key();
        crate::app::apply(
            &mut state,
            AppMessage::ConfirmRemoveInstalled {
                package: package.package.clone(),
                unique_key: key.clone(),
            },
        );
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::RemoveInstalled { .. })
        ));
        state.confirm_dialog = None;
        crate::app::apply(
            &mut state,
            AppMessage::ConfirmInstalledUpdate {
                package: package.package.clone(),
            },
        );
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::Update(..))
        ));
        state.confirm_dialog = None;
        state
            .installed_state
            .selected
            .insert("soar:demo@1.0".into());
        state
            .installed_state
            .selected
            .insert("soar:other@1.0".into());
        crate::app::apply(&mut state, AppMessage::ConfirmInstalledBatchRemove);
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::BatchRemoveInstalled { count: 2 })
        ));
    }

    /// Selecting the Installed page starts the first installed load.
    #[test]
    fn selecting_installed_starts_the_first_load() {
        let _ = std::panic::catch_unwind(crate::runtime::init);
        let mut state = AppState::default();
        assert!(!state.installed_state.loading);
        crate::app::apply(
            &mut state,
            AppMessage::SetView {
                view: crate::config::View::Installed,
            },
        );
        assert!(state.installed_state.loading);
        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert!(signals.installed_loading.get());
    }

    /// An empty state builds a page without touching a manager.
    #[test]
    fn an_empty_state_builds_a_page() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = render_installed(&state, &signals);
    }
}
