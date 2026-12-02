//! The Updates page: the updates managers offer and the actions for them.
//!
//! The view reads the application state and the mirrors the shell keeps. It
//! never calls a manager: every button sends an [`AppMessage`] through the
//! sender carried in the state, and the message pump applies it. Each value
//! that can change after the element tree is built is read from a mirror
//! inside a binding, so one write repaints only what shows it.

use smudge::core::channel::UiSender;
use smudge::core::element::{AnyElement, for_each};
use smudge::core::reactive::{Memo, RwSignal};
use smudge::image::load_svg_bytes;
use smudge::prelude::*;
use smudge::widgets::virtual_list_keyed;
use std::rc::Rc;

use crate::app::{AppMessage, AppState, ManagerLimit, UiSignals, UpdateLine};
use crate::assets::CHECK_ICON;
use crate::components::button::{labeled_button, sized_button, toolbar_button};
use crate::components::list::{CARD_ESTIMATE, spaced_row};
use crate::components::shown::shown;
use crate::core::privilege::PackageMode;
use crate::styles::{font_size, radius, spacing};
use crate::views::browse::{adapter_badge, format_bytes_pub};

/// Builds the Updates page from the state and its signal mirrors.
///
/// The header stays put while the list below it scrolls. Update All is shown
/// only while there are updates to apply and no work is in flight; Check and
/// the manager notes' Update all buttons follow the same busy flag. The
/// floating bar appears only while a unique key is selected.
pub fn render_updates(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let sender = state.ui_sender.clone();

    let entries = signals.update_entries.clone();
    let selection = signals.update_selection.clone();
    let loading = signals.updates_loading.clone();
    let checked = signals.updates_checked.clone();
    let error = signals.update_error.clone();
    let limits = signals.update_limits.clone();
    let updating = signals.updates_updating.clone();
    let progress = signals.update_progress.clone();
    let output_open = signals.output_open.clone();
    let output_lines = signals.output_lines.clone();
    let output_keys = signals.output_keys.clone();
    let syncing = signals.syncing.clone();
    let mode = signals.current_mode.clone();
    let scope_note = signals.updates_scope_note.clone();

    let title_mode = mode.clone();
    let subtitle_mode = mode.clone();
    let mut title_block = column()
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(
            label(move || match title_mode.get() {
                PackageMode::User => "Updates (User)".to_string(),
                PackageMode::System => "Updates (System)".to_string(),
            })
            .text_size(font_size::TITLE)
            .weight(FontWeight::SEMI_BOLD),
        )
        .child(
            label(move || match subtitle_mode.get() {
                PackageMode::User => "Available updates for your user packages.".to_string(),
                PackageMode::System => "Available updates for system packages.".to_string(),
            })
            .text_size(font_size::SMALL)
            .text_color(ColorToken::TEXT_MUTED),
        );

    let note_when = scope_note.clone();
    title_block = title_block.child(
        shown(
            move || note_when.get().is_some(),
            move || {
                let note_text = scope_note.clone();
                label(move || note_text.get().unwrap_or_default())
                    .text_size(font_size::CAPTION)
                    .text_color(ColorToken::TEXT_MUTED)
            },
        )
        .column(),
    );

    let busy_loading = loading.clone();
    let busy_updating = updating.clone();
    let is_busy = move || busy_loading.get() || busy_updating.get().is_some();

    let update_all_sender = sender.clone();
    let update_all_entries = entries.clone();
    let update_all_busy = is_busy.clone();
    let update_all = sized_button("Update All", font_size::SMALL)
        .primary()
        .padding_xy(Size {
            width: 18.0,
            height: spacing::SM,
        })
        .corner_radius(radius::MD)
        .on_press(move || {
            if let Some(sender) = &update_all_sender {
                let _ = sender.send(AppMessage::ConfirmUpdateAll);
            }
        })
        .hidden(move || update_all_entries.get().is_empty() || update_all_busy());

    let check_busy = is_busy.clone();
    let check_sender = sender.clone();
    let check = toolbar_button("Check")
        .on_press(move || {
            if let Some(sender) = &check_sender {
                let _ = sender.send(AppMessage::CheckUpdates);
            }
        })
        .hidden(move || check_busy());

    let sync_sender = sender.clone();
    let syncing_label = syncing.clone();
    let sync = toolbar_button(move || {
        if syncing_label.get() {
            "Syncing...".to_string()
        } else {
            "Sync".to_string()
        }
    })
    .on_press(move || {
        if let Some(sender) = &sync_sender {
            let _ = sender.send(AppMessage::SyncRepos);
        }
    });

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
                .child(update_all)
                .child(check)
                .child(sync),
        );

    let results = render_results(
        &sender,
        &entries,
        &selection,
        &loading,
        &checked,
        &error,
        &updating,
        &progress,
        &output_open,
        &output_lines,
        &output_keys,
    );
    let mut body = column()
        .grow(1.0)
        .min_height(px(0.0))
        .width(pct(100.0))
        .padding(px(spacing::XL))
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(header);

    let note_limits = limits.clone();
    let note_checked = checked.clone();
    let note_sender = sender.clone();
    let note_progress = progress.clone();
    let note_open = output_open.clone();
    let note_lines = output_lines.clone();
    let note_keys = output_keys.clone();
    let note_busy = loading.clone();
    let note_updating = updating.clone();
    let when_checked = note_checked.clone();
    let when_limits = note_limits.clone();
    body = body.child(
        shown(
            move || when_checked.get() && !when_limits.get().is_empty(),
            move || {
                render_notes(
                    &note_sender,
                    &note_checked,
                    &note_limits,
                    &note_progress,
                    &note_open,
                    &note_lines,
                    &note_keys,
                    &note_updating,
                    &note_busy,
                )
            },
        )
        .column(),
    );

    body = body.child(results);

    let selection_when = selection.clone();
    let bar_selection = selection.clone();
    let bar_sender = sender.clone();
    body = body.child(
        shown(move || !selection_when.get().is_empty(), {
            move || update_action_bar(bar_selection.clone(), bar_sender.clone())
        })
        .column(),
    );

    body
}

/// Builds the results region, switching between loading, error, empty and
/// list states as the mirrors report them.
fn render_results(
    sender: &Option<UiSender<AppMessage>>,
    entries: &RwSignal<Rc<[UpdateLine]>>,
    selection: &RwSignal<Vec<String>>,
    loading: &RwSignal<bool>,
    checked: &RwSignal<bool>,
    error: &RwSignal<Option<String>>,
    updating: &RwSignal<Option<String>>,
    progress: &RwSignal<Vec<crate::app::PackageLine>>,
    output_open: &RwSignal<Option<String>>,
    output_lines: &RwSignal<Vec<String>>,
    output_keys: &RwSignal<Vec<String>>,
) -> AnyElement {
    let loading_entries = entries.clone();
    let loading_flag = loading.clone();
    let first_load_grow = entries.clone();
    let first_load_loading = loading.clone();
    let first_load = shown(
        move || loading_flag.get() && loading_entries.get().is_empty(),
        || {
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label("Checking for updates...").text_size(font_size::BODY))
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
                let error_text = error_text.clone();
                column()
                    .width(pct(100.0))
                    .height(pct(100.0))
                    .align_items(Align::Center)
                    .justify_content(Justify::Center)
                    .child(
                        label(move || format!("Failed: {}", error_text.get().unwrap_or_default()))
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

    let empty_entries = entries.clone();
    let empty_loading = loading.clone();
    let empty_error = error.clone();
    let empty_checked = checked.clone();
    let empty_grow = entries.clone();
    let empty_load_grow = loading.clone();
    let empty_error_grow = error.clone();
    let empty = shown(
        move || {
            !empty_loading.get() && empty_error.get().is_none() && empty_entries.get().is_empty()
        },
        move || {
            let empty_checked = empty_checked.clone();
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(
                    label(move || {
                        if empty_checked.get() {
                            "All packages are up to date".to_string()
                        } else {
                            "Click Check to look for updates".to_string()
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
            let sender = sender.clone();
            let selection = selection.clone();
            let updating = updating.clone();
            let progress = progress.clone();
            let output_open = output_open.clone();
            let output_lines = output_lines.clone();
            let output_keys = output_keys.clone();
            let rows_entries = entries.clone();
            move || {
                let all_entries = rows_entries.clone();
                virtual_list_keyed(
                    move || all_entries.get(),
                    |line: &UpdateLine| line.key.clone(),
                    CARD_ESTIMATE,
                    {
                        let sender = sender.clone();
                        let selection = selection.clone();
                        let updating = updating.clone();
                        let progress = progress.clone();
                        let output_open = output_open.clone();
                        let output_lines = output_lines.clone();
                        let output_keys = output_keys.clone();
                        let entries_for_rows = rows_entries.clone();
                        move |line: &UpdateLine| {
                            spaced_row(update_card(
                                line,
                                sender.clone(),
                                row_entry(&entries_for_rows, &line.key),
                                selection.clone(),
                                updating.clone(),
                                progress.clone(),
                                output_open.clone(),
                                output_lines.clone(),
                                output_keys.clone(),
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

/// Builds the per-manager notes that explain what a manager cannot offer.
///
/// A manager that cannot list updates but can update everything it holds gets
/// an Update all button only while `can_update_all` still holds and no work is
/// in flight. While that manager is working, its status pill and output panel
/// take the button's place.
fn render_notes(
    sender: &Option<UiSender<AppMessage>>,
    checked: &RwSignal<bool>,
    limits: &RwSignal<Vec<ManagerLimit>>,
    progress: &RwSignal<Vec<crate::app::PackageLine>>,
    output_open: &RwSignal<Option<String>>,
    output_lines: &RwSignal<Vec<String>>,
    output_keys: &RwSignal<Vec<String>>,
    updating: &RwSignal<Option<String>>,
    loading: &RwSignal<bool>,
) -> AnyElement {
    let notes_checked = checked.clone();
    let notes_limits = limits.clone();
    shown(
        move || notes_checked.get() && !notes_limits.get().is_empty(),
        {
            let sender = sender.clone();
            let notes_limits = limits.clone();
            let progress = progress.clone();
            let output_open = output_open.clone();
            let output_lines = output_lines.clone();
            let output_keys = output_keys.clone();
            let updating = updating.clone();
            let loading = loading.clone();
            move || {
                let all_limits = notes_limits.clone();
                column()
                    .width(pct(100.0))
                    .gap(Size {
                        width: spacing::XS,
                        height: spacing::XS,
                    })
                    .child(
                        for_each(
                            { move || all_limits.get() },
                            |limit: &ManagerLimit| limit.adapter_id.clone(),
                            {
                                let sender = sender.clone();
                                let progress = progress.clone();
                                let output_open = output_open.clone();
                                let output_lines = output_lines.clone();
                                let output_keys = output_keys.clone();
                                let updating = updating.clone();
                                let loading = loading.clone();
                                let limits_for_rows = notes_limits.clone();
                                move |limit: ManagerLimit| {
                                    manager_note(
                                        &limit,
                                        sender.clone(),
                                        limits_for_rows.clone(),
                                        progress.clone(),
                                        output_open.clone(),
                                        output_lines.clone(),
                                        output_keys.clone(),
                                        updating.clone(),
                                        loading.clone(),
                                    )
                                }
                            },
                        )
                        .column()
                        .width(pct(100.0))
                        .gap(Size {
                            width: spacing::XS,
                            height: spacing::XS,
                        }),
                    )
            }
        },
    )
    .into_any()
}

/// Builds one manager's note, its update-all button or its status pill.
fn manager_note(
    limit: &ManagerLimit,
    sender: Option<UiSender<AppMessage>>,
    limits: RwSignal<Vec<ManagerLimit>>,
    progress: RwSignal<Vec<crate::app::PackageLine>>,
    output_open: RwSignal<Option<String>>,
    output_lines: RwSignal<Vec<String>>,
    output_keys: RwSignal<Vec<String>>,
    updating: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
) -> AnyElement {
    let manager_key = crate::core::adapter::manager_progress_key(&limit.adapter_id);
    let adapter_id = limit.adapter_id.clone();
    let fallback_name = limit.adapter_name.clone();
    let fallback_said = limit.said.clone();

    let note = row()
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::SM,
        })
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(
            label({
                let limits_for_text = limits.clone();
                let id = adapter_id.clone();
                let name = fallback_name.clone();
                let said = fallback_said.clone();
                move || match limit_from(&limits_for_text, &id) {
                    Some(current) => format!("{} {}", current.adapter_name, current.said),
                    None => format!("{} {}", name, said),
                }
            })
            .grow(1.0)
            .min_width(px(0.0))
            .text_size(font_size::SMALL)
            .text_color(ColorToken::TEXT_MUTED),
        );

    let pill_sender = sender.clone();
    let pill_open = output_open.clone();
    let pill_keys = output_keys.clone();
    let pill_progress = progress.clone();
    let pill_key = manager_key.clone();
    let pill_status_key = pill_key.clone();
    let pill_output_key = pill_key.clone();
    let pill_label_key = pill_key.clone();
    let pill_when_progress = progress.clone();
    let pill_when_key = manager_key.clone();
    let pill = panel().hidden(move || !has_status(&pill_when_progress, &pill_when_key));
    let pill = pill.child(crate::views::output::status_pill_reactive(
        pill_sender,
        pill_open,
        move || has_output(&pill_keys, &pill_output_key),
        &pill_status_key,
        move || status_text(&pill_progress, &pill_label_key),
    ));

    let button_sender = sender.clone();
    let button_limits = limits.clone();
    let button_id = adapter_id.clone();
    let button_fallback = fallback_name.clone();
    let when_limits = limits.clone();
    let when_id = adapter_id.clone();
    let when_progress = progress.clone();
    let when_key = manager_key.clone();
    let when_updating = updating.clone();
    let when_loading = loading.clone();
    let update_all = toolbar_button("Update all")
        .shrink(0.0)
        .on_press(move || {
            if let Some(sender) = &button_sender {
                let name = limit_from(&button_limits, &button_id)
                    .map(|limit| limit.adapter_name)
                    .unwrap_or_else(|| button_fallback.clone());
                let _ = sender.send(AppMessage::ConfirmUpdateEverythingIn {
                    adapter_id: button_id.clone(),
                    adapter_name: name,
                });
            }
        })
        .hidden(move || {
            !limit_from(&when_limits, &when_id).is_some_and(|limit| limit.can_update_all)
                || has_status(&when_progress, &when_key)
                || when_updating.get().is_some()
                || when_loading.get()
        });

    let note = note.child(pill).child(update_all);

    let titled = limit_from(&limits, &adapter_id)
        .map(|limit| format!("{} · {}", limit.adapter_id, limit.adapter_name))
        .unwrap_or_else(|| format!("{} · {}", adapter_id, fallback_name));
    column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(note)
        .child(gated_output_log(
            &sender,
            &output_open,
            &output_lines,
            &manager_key,
            &titled,
        ))
        .into_any()
}

/// Builds the floating bar shown while updates are selected.
///
/// The count and the button label are read from the selection mirror inside
/// bindings, and the confirm message carries the count as it stands when the
/// button is pressed.
fn update_action_bar(
    selection: RwSignal<Vec<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let clear_sender = sender.clone();
    let count_label = selection.clone();
    let update_sender = sender;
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
                                let _ = sender.send(AppMessage::ClearUpdateSelection);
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
                        .background(ColorToken::ACCENT)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &update_sender {
                                let _ = sender.send(AppMessage::ConfirmUpdateBatch);
                            }
                        })
                        .child(
                            label(move || format!("Update {}", selection.get().len()))
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken::ACCENT_TEXT),
                        ),
                ),
        )
        .into_any()
}

/// Builds one update card with reactive selection, status and output panel.
fn update_card(
    line: &UpdateLine,
    sender: Option<UiSender<AppMessage>>,
    entry: Memo<Option<UpdateLine>>,
    selection: RwSignal<Vec<String>>,
    updating: RwSignal<Option<String>>,
    progress: RwSignal<Vec<crate::app::PackageLine>>,
    output_open: RwSignal<Option<String>>,
    output_lines: RwSignal<Vec<String>>,
    output_keys: RwSignal<Vec<String>>,
) -> AnyElement {
    let key = line.key.clone();
    let progress_key = line.progress_key.clone();
    let adapter_id = line.adapter_id.clone();

    let tick_sender = sender.clone();
    let bg_signal = selection.clone();
    let bg_key = key.clone();
    let border_signal = selection.clone();
    let border_key = key.clone();
    let check_when = selection.clone();
    let check_key = key.clone();
    let press_key = key.clone();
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
                let _ = sender.send(AppMessage::ToggleUpdateSelection {
                    key: press_key.clone(),
                });
            }
        })
        .child(
            shown(
                move || check_when.get().contains(&check_key),
                || {
                    image(load_svg_bytes(CHECK_ICON, 12.0))
                        .width(px(12.0))
                        .height(px(12.0))
                },
            )
            .column(),
        );

    let header = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(
            label({
                let rows = entry.clone();
                let fallback = line.name.clone();
                move || {
                    rows.get()
                        .map(|update| update.name)
                        .unwrap_or_else(|| fallback.clone())
                }
            })
            .min_width(px(0.0))
            .max_lines(Some(1))
            .text_size(font_size::HEADING)
            .weight(FontWeight::SEMI_BOLD),
        )
        .child(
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
                .child(
                    label({
                        let rows = entry.clone();
                        let fallback = line.current_version.clone();
                        move || {
                            rows.get()
                                .map(|update| update.current_version)
                                .unwrap_or_else(|| fallback.clone())
                        }
                    })
                    .text_size(font_size::CAPTION)
                    .text_color(ColorToken::TEXT_MUTED),
                ),
        )
        .child(
            label("\u{2192}")
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        )
        .child(
            panel()
                .padding_xy(Size {
                    width: spacing::XS,
                    height: spacing::XXXS,
                })
                .corner_radius(radius::SM)
                .background(ColorToken("success_faint"))
                .border(1.0)
                .border_color(ColorToken("success_soft"))
                .child(
                    label({
                        let rows = entry.clone();
                        let fallback = line.new_version.clone();
                        move || {
                            rows.get()
                                .map(|update| update.new_version)
                                .unwrap_or_else(|| fallback.clone())
                        }
                    })
                    .text_size(font_size::CAPTION)
                    .weight(FontWeight::MEDIUM)
                    .text_color(ColorToken("success")),
                ),
        )
        .child(adapter_badge(&adapter_id));

    let mut info_row = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .min_width(px(0.0));

    info_row = info_row.child(shown(
        {
            let rows = entry.clone();
            move || rows.get().and_then(|update| update.download_size).is_some()
        },
        {
            let rows = entry.clone();
            move || {
                let rows = rows.clone();
                label(move || {
                    let bytes = rows
                        .get()
                        .and_then(|update| update.download_size)
                        .unwrap_or(0);
                    format!("Download: {}", format_bytes_pub(bytes))
                })
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED)
            }
        },
    ));

    info_row = info_row.child(
        panel()
            .shrink(0.0)
            .padding_xy(Size {
                width: spacing::XS,
                height: spacing::XXXS,
            })
            .corner_radius(radius::SM)
            .background(ColorToken("warning_faint"))
            .border(1.0)
            .border_color(ColorToken("warning_soft"))
            .hidden({
                let rows = entry.clone();
                move || !rows.get().is_some_and(|update| update.is_security)
            })
            .child(
                label("Security")
                    .text_size(font_size::BADGE)
                    .weight(FontWeight::MEDIUM)
                    .text_color(ColorToken("warning")),
            ),
    );

    let bar_progress = progress.clone();
    let bar_key = progress_key.clone();
    let mut left = column()
        .grow(1.0)
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(header)
        .child(info_row)
        .child(shown(
            {
                let bar_progress = bar_progress.clone();
                let bar_key = bar_key.clone();
                move || has_progress(&bar_progress, &bar_key)
            },
            move || {
                let width_progress = bar_progress.clone();
                let width_key = bar_key.clone();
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
                                let fraction = progress_fraction(&width_progress, &width_key);
                                pct(fraction * 100.0)
                            }),
                    )
            },
        ));

    let busy_progress = progress.clone();
    let busy_updating = updating.clone();
    let busy_key = progress_key.clone();
    left = left.child(shown(
        {
            let busy_progress = busy_progress.clone();
            let busy_updating = busy_updating.clone();
            let busy_key = busy_key.clone();
            move || {
                let state = busy_updating.get();
                state.as_deref() == Some("__all__")
                    || state.as_deref() == Some(busy_key.as_str())
                    || (state.as_deref() == Some("__batch__")
                        && has_status(&busy_progress, &busy_key))
            }
        },
        {
            let pill_sender_base = sender.clone();
            let pill_open_base = output_open.clone();
            let pill_keys_base = output_keys.clone();
            move || {
                let pill_sender = pill_sender_base.clone();
                let pill_open = pill_open_base.clone();
                let pill_progress = busy_progress.clone();
                let pill_keys = pill_keys_base.clone();
                let key = busy_key.clone();
                let status_key = key.clone();
                let output_key = key.clone();
                let label_key = key.clone();
                panel().child(crate::views::output::status_pill_reactive(
                    pill_sender,
                    pill_open,
                    move || has_output(&pill_keys, &output_key),
                    &status_key,
                    move || status_text(&pill_progress, &label_key),
                ))
            }
        },
    ));

    let mut buttons = row().align_items(Align::Center).gap(Size {
        width: spacing::XS,
        height: spacing::XS,
    });

    let update_progress = progress.clone();
    let update_updating = updating.clone();
    let update_entries = entry.clone();
    let update_key = key.clone();
    let update_sender = sender.clone();
    let update_progress_key = progress_key.clone();
    buttons = buttons.child(shown(
        {
            let rows = update_entries.clone();
            let id = update_key.clone();
            let pkey = update_progress_key.clone();
            let when_progress = update_progress.clone();
            let when_updating = update_updating.clone();
            move || {
                rows.get().is_some_and(|update| update.can_update_one)
                    && !is_busy_key(&when_updating, &when_progress, &id, &pkey)
            }
        },
        {
            let rows = update_entries.clone();
            let button_sender = update_sender.clone();
            move || {
                let rows = rows.clone();
                let button_sender = button_sender.clone();
                labeled_button(
                    label("Update")
                        .text_size(font_size::SMALL)
                        .weight(FontWeight::MEDIUM),
                )
                .accessible_label("Update")
                .primary()
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .border(0.0)
                .on_press(move || {
                    if let Some(sender) = &button_sender {
                        if let Some(update) = rows.get() {
                            let _ = sender.send(AppMessage::ConfirmUpdate {
                                update: update.update.clone(),
                            });
                        }
                    }
                })
            }
        },
    ));

    let card_sender = sender.clone();
    let bg_signal = selection.clone();
    let bg_key = key.clone();
    let border_signal = selection.clone();
    let border_key = key.clone();
    let press_key = key.clone();
    let card = panel()
        .width(pct(100.0))
        .min_width(px(0.0))
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::MD,
        })
        .corner_radius(radius::MD)
        .background(move || {
            if bg_signal.get().contains(&bg_key) {
                smudge::core::theme::ColorValue::from(ColorToken::SURFACE_SELECTED)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::SURFACE)
            }
        })
        .border(1.0)
        .border_color(move || {
            if border_signal.get().contains(&border_key) {
                smudge::core::theme::ColorValue::from(ColorToken("primary_soft"))
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::BORDER)
            }
        })
        .cursor(Cursor::Pointer)
        .on_press(move || {
            if let Some(sender) = &card_sender {
                let _ = sender.send(AppMessage::ToggleUpdateSelection {
                    key: press_key.clone(),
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

    let titled_entities = entry.clone();
    let titled_fallback = format!("{} · {}", adapter_id, line.name);
    let titled = titled_entities
        .get()
        .map(|update| format!("{} · {}", update.adapter_id, update.name))
        .unwrap_or(titled_fallback);
    column()
        .width(pct(100.0))
        .child(card)
        .child(gated_output_log(
            &sender,
            &output_open,
            &output_lines,
            &progress_key,
            &titled,
        ))
        .into_any()
}

/// Mounts an output panel only while its own log is open.
///
/// The shared helper keeps a body hidden when the key is closed; this gate
/// keeps the whole panel, including its header and Hide button, out of the
/// tree until the status pill opens that key's log.
fn gated_output_log(
    sender: &Option<UiSender<AppMessage>>,
    open: &RwSignal<Option<String>>,
    lines: &RwSignal<Vec<String>>,
    key: &str,
    titled: &str,
) -> AnyElement {
    let when_open = open.clone();
    let open_key = key.to_string();
    let build_sender = sender.clone();
    let build_open = open.clone();
    let build_lines = lines.clone();
    let build_key = key.to_string();
    let build_title = titled.to_string();
    shown(
        move || when_open.get().as_deref() == Some(open_key.as_str()),
        move || {
            crate::views::output::render_output_log_owned(
                build_sender.clone(),
                build_open.clone(),
                build_lines.clone(),
                &build_key,
                &build_title,
            )
            .into_any()
        },
    )
    .into_any()
}

/// Follows the update whose unique key is `key`, so a card's bindings read
/// its own line instead of searching the whole list each time.
fn row_entry(entries: &RwSignal<Rc<[UpdateLine]>>, key: &str) -> Memo<Option<UpdateLine>> {
    let entries = entries.clone();
    let key = key.to_string();
    Memo::new(move || entries.with(|lines| lines.iter().find(|line| line.key == key).cloned()))
}

/// Finds the current form of one manager limit by its adapter id.
fn limit_from(limits: &RwSignal<Vec<ManagerLimit>>, adapter_id: &str) -> Option<ManagerLimit> {
    limits
        .get()
        .into_iter()
        .find(|limit| limit.adapter_id == adapter_id)
}

/// Whether an operation other than this card's update is in flight.
fn is_busy_key(
    updating: &RwSignal<Option<String>>,
    progress: &RwSignal<Vec<crate::app::PackageLine>>,
    key: &str,
    progress_key: &str,
) -> bool {
    let state = updating.get();
    state.as_deref() == Some("__all__")
        || state.as_deref() == Some(key)
        || (state.as_deref() == Some("__batch__") && has_status(progress, progress_key))
}

/// Whether the mirror holds a status for one progress key.
fn has_status(progress: &RwSignal<Vec<crate::app::PackageLine>>, key: &str) -> bool {
    progress.get().iter().any(|line| line.package_id == key)
}

/// Whether one progress key has a download fraction worth drawing.
fn has_progress(progress: &RwSignal<Vec<crate::app::PackageLine>>, key: &str) -> bool {
    progress
        .get()
        .iter()
        .any(|line| line.package_id == key && line.progress.is_some())
}

/// Whether one progress key has an output log with at least one line.
fn has_output(keys: &RwSignal<Vec<String>>, key: &str) -> bool {
    keys.get().iter().any(|entry| entry == key)
}

/// The status label recorded for one progress key, or an empty string.
fn status_text(progress: &RwSignal<Vec<crate::app::PackageLine>>, key: &str) -> String {
    progress
        .get()
        .iter()
        .find(|line| line.package_id == key)
        .map(|line| line.status.clone())
        .unwrap_or_default()
}

/// The fraction a download reports for one progress key, or zero.
fn progress_fraction(progress: &RwSignal<Vec<crate::app::PackageLine>>, key: &str) -> f32 {
    progress
        .get()
        .iter()
        .find(|line| line.package_id == key)
        .and_then(|line| line.progress)
        .unwrap_or(0.0)
}

#[cfg(test)]
/// Tests for the Updates page's limits, selection and confirm wiring.
mod tests {
    use super::*;
    use crate::core::adapter::{Adapter, AdapterInfo};
    use crate::core::capabilities::Capabilities;
    use crate::core::package::{InstallResult, InstalledPackage, Package, Update};
    use std::sync::Arc;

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
        ) -> crate::core::adapter::Result<Vec<Package>> {
            Ok(Vec::new())
        }

        async fn install(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstallResult>> {
            Ok(Vec::new())
        }

        async fn remove(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<()> {
            Ok(())
        }

        async fn update(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstallResult>> {
            Ok(Vec::new())
        }

        async fn list_installed(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstalledPackage>> {
            Ok(Vec::new())
        }

        async fn list_updates(&self, _: PackageMode) -> crate::core::adapter::Result<Vec<Update>> {
            Ok(Vec::new())
        }
    }

    /// Builds an adapter identity with the requested update capability flags.
    fn stub_info(id: &str, can_update_one: bool) -> AdapterInfo {
        let mut capabilities = Capabilities::default();
        capabilities.can_update = true;
        capabilities.can_update_one = can_update_one;
        capabilities.can_update_all = true;
        capabilities.can_list_updates = true;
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

    /// Builds an update with a known name, version and adapter.
    fn update(name: &str, version: &str, adapter_id: &str) -> Update {
        Update {
            package: Package {
                id: name.into(),
                name: name.into(),
                version: version.into(),
                adapter_id: adapter_id.into(),
                description: None,
                size: None,
                homepage: None,
                license: None,
                installed: true,
                update_available: true,
                category: None,
                tags: Vec::new(),
                icon_url: None,
            },
            current_version: version.into(),
            new_version: "2.0".into(),
            download_size: Some(2048),
            is_security: false,
            changelog_url: None,
        }
    }

    /// Registers one adapter with the requested update capability.
    fn state_with(adapter_id: &str, can_update_one: bool) -> AppState {
        let mut state = AppState::default();
        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info(adapter_id, can_update_one))));
        state
    }

    /// Two updates with the same name but different ids get distinct keys.
    #[test]
    fn selection_uses_unique_keys_not_just_names() {
        let first = update("demo", "1.0", "soar");
        let second = update("demo", "1.0", "brew");
        let first_key = crate::core::adapter::package_key("soar", "demo");
        let second_key = crate::core::adapter::package_key("brew", "demo");
        assert_ne!(first_key, second_key);

        let mut state = state_with("soar", true);
        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info("brew", true))));
        state.updates_state.updates = vec![first, second];
        crate::app::apply(
            &mut state,
            AppMessage::ToggleUpdateSelection {
                key: first_key.clone(),
            },
        );
        assert!(state.updates_state.selected.contains(&first_key));
        assert!(!state.updates_state.selected.contains(&second_key));

        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert_eq!(signals.update_selection.get(), vec![first_key]);
        let lines = signals.update_entries.get();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0].key,
            crate::core::adapter::package_key("soar", "demo")
        );
        assert_eq!(
            lines[1].key,
            crate::core::adapter::package_key("brew", "demo")
        );
    }

    /// A second toggle of the same key clears it, and Clear empties the rest.
    #[test]
    fn toggling_and_clearing_the_selection() {
        let mut state = state_with("soar", true);
        let key = crate::core::adapter::package_key("soar", "demo");
        crate::app::apply(
            &mut state,
            AppMessage::ToggleUpdateSelection { key: key.clone() },
        );
        assert!(state.updates_state.selected.contains(&key));
        crate::app::apply(
            &mut state,
            AppMessage::ToggleUpdateSelection { key: key.clone() },
        );
        assert!(state.updates_state.selected.is_empty());

        state.updates_state.selected.insert("soar:demo".into());
        crate::app::apply(&mut state, AppMessage::ClearUpdateSelection);
        assert!(state.updates_state.selected.is_empty());
    }

    /// Each manager-wide limit message and its update-all flag are preserved.
    #[test]
    fn each_limit_message_and_offer_is_kept() {
        let mut state = state_with("soar", false);
        state.updates_state.checked = true;
        state.updates_state.limits = vec![
            ManagerLimit {
                adapter_id: "soar".into(),
                adapter_name: "Soar".into(),
                said: "does not report which packages have updates.".into(),
                can_update_all: true,
            },
            ManagerLimit {
                adapter_id: "brew".into(),
                adapter_name: "Brew".into(),
                said: "updates everything it holds in one go.".into(),
                can_update_all: false,
            },
        ];
        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        let limits = signals.update_limits.get();
        assert_eq!(limits.len(), 2);
        assert_eq!(
            limits[0].said,
            "does not report which packages have updates."
        );
        assert!(limits[0].can_update_all);
        assert_eq!(limits[1].said, "updates everything it holds in one go.");
        assert!(!limits[1].can_update_all);
        assert!(limit_from(&signals.update_limits, "soar").is_some_and(|l| l.can_update_all));
        assert!(!limit_from(&signals.update_limits, "brew").is_some_and(|l| l.can_update_all));
    }

    /// A manager that cannot list updates still gets an update-all offer.
    #[test]
    fn a_manager_wide_update_offer_reaches_the_confirmation() {
        let mut state = state_with("soar", false);
        state.current_mode = PackageMode::System;
        crate::app::apply(
            &mut state,
            AppMessage::ConfirmUpdateEverythingIn {
                adapter_id: "soar".into(),
                adapter_name: "Soar".into(),
            },
        );
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::UpdateEverythingIn {
                ref adapter_id,
                ref adapter_name,
                mode: PackageMode::System,
            }) if adapter_id == "soar" && adapter_name == "Soar"
        ));
    }

    /// The header, batch, single and check messages reach the right actions.
    #[test]
    fn update_messages_open_the_right_confirmations() {
        let mut state = state_with("soar", true);
        crate::app::apply(&mut state, AppMessage::ConfirmUpdateAll);
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::UpdateAll(PackageMode::User))
        ));
        state.confirm_dialog = None;
        state.updates_state.selected.insert("soar:demo".into());
        state.updates_state.selected.insert("brew:demo".into());
        crate::app::apply(&mut state, AppMessage::ConfirmUpdateBatch);
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::BatchUpdate { count: 2 })
        ));
        state.confirm_dialog = None;
        crate::app::apply(
            &mut state,
            AppMessage::ConfirmUpdate {
                update: update("demo", "1.0", "soar"),
            },
        );
        assert!(matches!(
            state.confirm_dialog,
            Some(crate::app::ConfirmAction::Update(..))
        ));
    }

    /// The output-presence mirror follows each log independently of the open one.
    #[test]
    fn output_presence_is_tracked_for_every_key() {
        let mut state = AppState::default();
        crate::app::apply(
            &mut state,
            AppMessage::ProgressStatus {
                adapter_id: "soar".into(),
                package_id: "demo".into(),
                message: "a line".into(),
            },
        );
        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert!(has_output(&signals.output_keys, "soar:demo"));
        assert!(!has_output(&signals.output_keys, "soar:other"));
        assert!(signals.output_open.get().is_none());
    }

    /// A non-download phase does not draw a zero-percent progress bar.
    #[test]
    fn a_phase_without_a_fraction_has_no_progress_bar() {
        let progress = RwSignal::new(vec![crate::app::PackageLine {
            package_id: "soar:demo".into(),
            status: "Unpacking".into(),
            ..crate::app::PackageLine::default()
        }]);
        assert!(!has_progress(&progress, "soar:demo"));
        progress.set(vec![crate::app::PackageLine {
            package_id: "soar:demo".into(),
            status: "Downloading".into(),
            progress: Some(0.5),
            ..crate::app::PackageLine::default()
        }]);
        assert!(has_progress(&progress, "soar:demo"));
    }

    /// Selecting the Updates page starts the first update check.
    #[test]
    fn selecting_updates_starts_the_first_check() {
        let _ = std::panic::catch_unwind(crate::runtime::init);
        let mut state = AppState::default();
        assert!(!state.updates_state.loading);
        crate::app::apply(
            &mut state,
            AppMessage::SetView {
                view: crate::config::View::Updates,
            },
        );
        assert!(state.updates_state.loading);
        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert!(signals.updates_loading.get());
    }

    /// An empty state builds a page without touching a manager.
    #[test]
    fn an_empty_state_builds_a_page() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = render_updates(&state, &signals);
    }
}
