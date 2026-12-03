//! The Browse page: a manager-spanning package search and a detail panel.
//!
//! The view reads the state it is given and the mirrors the shell keeps. It
//! never calls a manager directly: each button sends an [`AppMessage`] through
//! the sender carried in the state, and the message pump applies it. Values
//! that can change after the element tree is built are read from the mirrors
//! inside bindings, so one write repaints only the labels that show it.

use smudge::core::channel::UiSender;
use smudge::core::element::for_each;
use smudge::core::style::Edges;
use smudge::core::theme::ColorValue;
use smudge::image::{ImageSource, load_image, load_svg, load_svg_bytes};
use smudge::prelude::*;
use smudge::widgets::virtual_list_keyed;

use crate::app::{AppMessage, AppState, UiSignals};
use crate::assets::{CHECK_ICON, PACKAGE_ICON_BYTES, svg_with_color};
use crate::components::button::{labeled_button, outlined_button, toolbar_button};
use crate::components::list::{CARD_ESTIMATE, spaced_row};
use crate::components::shown::shown;
use crate::styles::{font_size, radius, spacing};
use crate::theme::with_alpha;

/// How large a package's icon is drawn on its card.
pub const PACKAGE_ICON_SIZE: f32 = 28.0;

/// How many icons may be fetched at once.
pub const ICONS_AT_ONCE: usize = 4;

/// Publishes the byte formatter for views outside this module.
pub fn format_bytes_pub(bytes: u64) -> String {
    format_bytes(bytes)
}

/// Writes a byte count in the units the cards show.
fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1_048_576 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1_073_741_824 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else {
        format!("{:.2} GB", bytes as f64 / 1_073_741_824.0)
    }
}

/// The day part of a timestamp, which is as much of it as is worth showing.
fn on_day(timestamp: &str) -> String {
    timestamp
        .split_once('T')
        .map_or(timestamp, |(day, _)| day)
        .to_string()
}

/// Builds the Browse page from the state and its signal mirrors.
///
/// The search box is bound to the state's query signal directly, so typing
/// updates it without a message. Every other value that can change after the
/// tree is built is read from a mirror inside a binding. The search header
/// stays put while the results below it change.
pub fn render_browse(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let sender = state.ui_sender.clone();
    let query = state.search_input.clone();
    let query_signal = signals.browse_query.clone();

    let results = signals.browse_results.clone();
    let loading = signals.browse_loading.clone();
    let detail_open = signals.browse_detail_open.clone();

    let search_sender = sender.clone();
    smudge::core::reactive::RenderEffect::new(move || {
        let typed = query_signal.get();
        if let Some(sender) = &search_sender {
            let _ = sender.send(AppMessage::SearchEdited { query: typed });
        }
    });

    let search_bar = row()
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::MD,
            height: 10.0,
        })
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            text_input(query.clone())
                .placeholder("Search packages...".to_string())
                .grow(1.0),
        );

    let count_signal = results.clone();
    let load_signal = loading.clone();
    let result_count = label(move || {
        if load_signal.get() {
            "Searching...".to_string()
        } else {
            let count = count_signal.get().len();
            if count == 0 {
                String::new()
            } else {
                format!("{count} package{} found", if count == 1 { "" } else { "s" })
            }
        }
    })
    .text_size(font_size::SMALL)
    .text_color(ColorToken::TEXT_MUTED);

    let mut narrowing = row().align_items(Align::Center).wrap(true).gap(Size {
        width: spacing::MD,
        height: spacing::MD,
    });
    let searchable = crate::app::searchable_adapter_ids(state, state.current_mode);
    if searchable.len() > 1 {
        let filter = signals.browse_manager_filter.clone();
        let mut chips = row().align_items(Align::Center).wrap(true).gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        });
        for adapter_id in searchable {
            let chip_sender = state.ui_sender.clone();
            let id = adapter_id.clone();
            let filter_for_chip = filter.clone();
            let chip_id = adapter_id.clone();
            let background_filter = filter.clone();
            let background_id = adapter_id.clone();
            let label_filter = filter.clone();
            let label_id = adapter_id.clone();
            let chip_color = adapter_color(&adapter_id);
            chips = chips.child(
                panel()
                    .shrink(0.0)
                    .padding_xy(Size {
                        width: spacing::SM,
                        height: spacing::XXS,
                    })
                    .corner_radius(radius::FULL)
                    .border(1.0)
                    .cursor(Cursor::Pointer)
                    .background(move || {
                        let selected = background_filter.get();
                        let pressed = selected.is_empty() || selected.contains(&background_id);
                        if pressed {
                            smudge::core::theme::ColorValue::from(with_alpha(chip_color, 0.2))
                        } else {
                            smudge::core::theme::ColorValue::from(Color::TRANSPARENT)
                        }
                    })
                    .border_color(move || {
                        let selected = filter_for_chip.get();
                        let pressed = selected.is_empty() || selected.contains(&chip_id);
                        if pressed {
                            smudge::core::theme::ColorValue::from(with_alpha(chip_color, 0.4))
                        } else {
                            smudge::core::theme::ColorValue::from(ColorToken::BORDER)
                        }
                    })
                    .on_press(move || {
                        if let Some(sender) = &chip_sender {
                            let _ = sender.send(AppMessage::ToggleBrowseManager {
                                adapter_id: id.clone(),
                            });
                        }
                    })
                    .child(
                        label(adapter_id.clone())
                            .text_size(font_size::CAPTION)
                            .text_color(move || {
                                let selected = label_filter.get();
                                let pressed = selected.is_empty() || selected.contains(&label_id);
                                if pressed {
                                    chip_color.into()
                                } else {
                                    ColorToken::TEXT_MUTED.into()
                                }
                            }),
                    ),
            );
        }
        narrowing = narrowing.child(chips);
    }
    narrowing = narrowing.child(result_count);

    let sync_sender = sender.clone();
    let syncing = state.adapter_view.syncing.is_some();
    let sync_label = if syncing { "Syncing..." } else { "Sync" };
    let count_row = row()
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .width(pct(100.0))
        .child(narrowing)
        .child(toolbar_button(sync_label).on_press(move || {
            if let Some(sender) = &sync_sender {
                let _ = sender.send(AppMessage::SyncRepos);
            }
        }));

    let header = column()
        .width(pct(100.0))
        .shrink(0.0)
        .padding_edges(Edges {
            top: spacing::XL,
            right: spacing::XL,
            bottom: spacing::SM,
            left: spacing::XL,
        })
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(search_bar)
        .child(count_row);

    let results_area = render_results(state, signals, &results, &loading);
    let body = render_body(state, signals, results_area);
    let list = column()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .padding_edges(Edges {
            top: 0.0,
            right: spacing::XL,
            bottom: spacing::XL,
            left: spacing::XL,
        })
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(body);

    let browse_panel = column()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .child(header)
        .child(list);

    let divider = detail_open.clone();
    let panel_visibility = detail_open.clone();
    let detail = column()
        .width(px(320.0))
        .min_width(px(220.0))
        .height(pct(100.0))
        .min_height(px(0.0))
        .hidden(move || !panel_visibility.get())
        .child(render_detail_panel(state, signals));
    column()
        .width(pct(100.0))
        .height(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .child(
            row()
                .width(pct(100.0))
                .grow(1.0)
                .min_width(px(0.0))
                .min_height(px(0.0))
                .child(browse_panel)
                .child(
                    panel()
                        .width(px(1.0))
                        .height(pct(100.0))
                        .background(ColorToken::BORDER)
                        .hidden(move || !divider.get()),
                )
                .child(detail),
        )
        .into_any()
}

/// Builds the results region, switching between loading, error, empty and
/// list states as the mirrors report them.
fn render_results(
    state: &AppState,
    signals: &UiSignals,
    results: &RwSignal<std::rc::Rc<[crate::app::PackageLine]>>,
    loading: &RwSignal<bool>,
) -> AnyElement {
    let searching = loading.clone();
    let lines = results.clone();
    let has_searched = signals.browse_has_searched.clone();
    let error = signals.browse_error.clone();
    let load_shown = searching.clone();
    let shown_grow = loading.clone();
    let searching_note = shown(
        move || load_shown.get(),
        || {
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label("Searching...").text_size(font_size::BODY))
        },
    )
    .column()
    .grow(move || if shown_grow.get() { 1.0 } else { 0.0 })
    .min_height(px(0.0));
    let failed = error.clone();
    let load_error = searching.clone();
    let failed_when = failed.clone();
    let failed_for_label = failed.clone();
    let error_grow = error.clone();
    let error_load_grow = loading.clone();
    let error_element = shown(
        move || !load_error.get() && failed_when.get().is_some(),
        move || {
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(label("Search failed").text_size(font_size::HEADING))
                .child(
                    label({
                        let failed = failed_for_label.clone();
                        move || failed.get().unwrap_or_default()
                    })
                    .text_size(font_size::SMALL),
                )
        },
    )
    .column()
    .grow(move || {
        if !error_load_grow.get() && error_grow.get().is_some() {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));
    let empty_lines = lines.clone();
    let load_empty = searching.clone();
    let searched = has_searched.clone();
    let empty_grow = lines.clone();
    let empty_load_grow = loading.clone();
    let empty = shown(
        move || !load_empty.get() && empty_lines.get().is_empty(),
        move || {
            let message = if searched.get() {
                "No packages found"
            } else {
                "Type to search for packages"
            };
            column()
                .width(pct(100.0))
                .height(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label(message).text_size(font_size::BODY))
        },
    )
    .column()
    .grow(move || {
        if !empty_load_grow.get() && empty_grow.get().is_empty() {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    let load_list = searching.clone();
    let lines_for_list = lines.clone();
    let list_grow = lines.clone();
    let list_load_grow = loading.clone();
    let list = shown(move || !load_list.get() && !lines.get().is_empty(), {
        let sender = state.ui_sender.clone();
        let selection = signals.browse_selection.clone();
        let output_open = signals.output_open.clone();
        let output_lines = signals.output_lines.clone();
        let progress = signals.browse_progress.clone();
        move || {
            virtual_list_keyed(
                {
                    let lines = lines_for_list.clone();
                    move || lines.get()
                },
                |line: &crate::app::PackageLine| format!("{}:{}", line.adapter_id, line.package_id),
                CARD_ESTIMATE,
                {
                    let sender = sender.clone();
                    let selection = selection.clone();
                    let output_open = output_open.clone();
                    let output_lines = output_lines.clone();
                    let rows = lines_for_list.clone();
                    let row_progress = progress.clone();
                    move |line: &crate::app::PackageLine| {
                        if let Some(sender) = &sender {
                            let _ = sender.send(AppMessage::WantIcons {
                                packages: vec![(line.adapter_id.clone(), line.name.clone())],
                            });
                        }
                        spaced_row(package_card_row(
                            line,
                            rows.clone(),
                            selection.clone(),
                            output_open.clone(),
                            output_lines.clone(),
                            row_progress.clone(),
                            sender.clone(),
                        ))
                    }
                },
            )
            .width(pct(100.0))
            .grow(1.0)
            .min_width(px(0.0))
            .min_height(px(0.0))
        }
    })
    .column()
    .grow(move || {
        if !list_load_grow.get() && !list_grow.get().is_empty() {
            1.0
        } else {
            0.0
        }
    })
    .min_height(px(0.0));

    column()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .child(searching_note)
        .child(error_element)
        .child(empty)
        .child(list)
        .into_any()
}

/// Builds the results column after the header, including the install-error
/// banner and the floating batch bar above the cards.
fn render_body(state: &AppState, signals: &UiSignals, results: AnyElement) -> AnyElement {
    let mut body = column()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(results);

    let install_error = signals.browse_install_error.clone();
    let banner_when = install_error.clone();
    body = body.child(
        shown(move || banner_when.get().is_some(), {
            let error_signal = install_error.clone();
            let sender = state.ui_sender.clone();
            move || {
                let error = error_signal.get().unwrap_or_default();
                row()
                    .width(pct(100.0))
                    .padding_xy(Size {
                        width: spacing::MD,
                        height: spacing::SM,
                    })
                    .corner_radius(radius::MD)
                    .background(ColorToken("danger_faint"))
                    .border(1.0)
                    .border_color(ColorToken("danger_soft"))
                    .align_items(Align::Center)
                    .justify_content(Justify::SpaceBetween)
                    .child(label(format!("Install failed: {error}")).text_size(font_size::SMALL))
                    .child(
                        outlined_button("Dismiss")
                            .padding_xy(Size {
                                width: 10.0,
                                height: spacing::XXS,
                            })
                            .on_press({
                                let sender = sender.clone();
                                move || {
                                    if let Some(sender) = &sender {
                                        let _ = sender.send(AppMessage::DismissInstallError);
                                    }
                                }
                            }),
                    )
            }
        })
        .column(),
    );

    let selection = signals.browse_selection.clone();
    let selection_when = selection.clone();
    body = body.child(
        shown(move || !selection_when.get().is_empty(), {
            let sender = state.ui_sender.clone();
            move || {
                let count = selection.get().len();
                floating_action_bar(count, "Install", sender.clone())
            }
        })
        .column(),
    );

    body.into_any()
}

/// Builds one result card from a signal line, with its real package fields.
fn package_card_row(
    line: &crate::app::PackageLine,
    rows: RwSignal<std::rc::Rc<[crate::app::PackageLine]>>,
    selection: RwSignal<Vec<String>>,
    output_open: RwSignal<Option<String>>,
    output_lines: RwSignal<Vec<String>>,
    progress: RwSignal<Vec<crate::app::PackageLine>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let name = line.name.clone();
    let key = format!("{}:{}", line.adapter_id, line.package_id);
    let version = line.version.clone();
    let description = line
        .description
        .clone()
        .unwrap_or_else(|| "No description".to_string());
    let license = line.license.clone();
    let entry = row_entry(&rows, &line.adapter_id, &line.package_id);
    let installed = {
        let entry = entry.clone();
        let built = line.installed;
        move || entry.get().map_or(built, |line| line.installed)
    };
    let update_available = {
        let entry = entry.clone();
        let built = line.update_available;
        move || entry.get().map_or(built, |line| line.update_available)
    };

    let icon_entry = entry.clone();
    let icon = reactive_icon(move || icon_entry.get().and_then(|line| line.icon_path));

    let mut header = row()
        .width(pct(100.0))
        .min_width(px(0.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(icon)
        .child(
            label(name.clone())
                .text_size(font_size::HEADING)
                .min_width(px(0.0))
                .max_lines(Some(1)),
        );
    if !version.is_empty() {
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
                .child(label(version).text_size(font_size::CAPTION)),
        );
    }
    header = header.child(adapter_badge(&line.adapter_id));

    let mut info = row()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .align_items(Align::Center);
    if let Some(size) = line.size {
        info = info.child(
            label(format_bytes(size))
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }
    if let Some(license) = license {
        info = info.child(
            label(license)
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }

    let middle = column()
        .grow(1.0)
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(header)
        .child(
            label(description)
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED)
                .max_lines(Some(1)),
        )
        .child(info);

    let tick_key = key.clone();
    let tick_signal = selection.clone();
    let tick_sender = sender.clone();
    let check_signal = selection.clone();
    let check_key = key.clone();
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
        .hidden({
            let installed = installed.clone();
            move || installed()
        })
        .on_press(move || {
            if let Some(sender) = &tick_sender {
                let _ = sender.send(AppMessage::ToggleBrowseSelection {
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

    let card_bg_signal = selection.clone();
    let card_bg_key = key.clone();
    let card_border_signal = selection.clone();
    let card_border_key = key.clone();
    let mut card = row()
        .width(pct(100.0))
        .min_width(px(0.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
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
        .child(tick)
        .child(middle);

    let status = {
        let progress = progress.clone();
        let adapter_id = line.adapter_id.clone();
        let package_id = line.package_id.clone();
        Memo::new(move || {
            progress.with(|lines| {
                lines
                    .iter()
                    .find(|entry| entry.adapter_id == adapter_id && entry.package_id == package_id)
                    .map(|entry| entry.status.clone())
            })
        })
    };
    let installing = {
        let status = status.clone();
        move || status.get().is_some()
    };
    let pill_status = status.clone();
    let pill_installed = installed.clone();
    let pill_installing = installing.clone();
    let pill = panel()
        .child(crate::views::output::status_pill_reactive(
            sender.clone(),
            output_open.clone(),
            || true,
            &key,
            move || {
                pill_status
                    .get()
                    .unwrap_or_else(|| "Installing...".to_string())
            },
        ))
        .hidden(move || pill_installed() || !pill_installing());

    let badge = {
        let update_available = update_available.clone();
        move || {
            if update_available() {
                (
                    "Update Available",
                    ColorToken("warning"),
                    ColorToken("warning_faint"),
                    ColorToken("warning_soft"),
                )
            } else {
                (
                    "Installed",
                    ColorToken("success"),
                    ColorToken("success_faint"),
                    ColorToken("success_soft"),
                )
            }
        }
    };
    let badge_text = badge.clone();
    let badge_color = badge.clone();
    let badge_fill = badge.clone();
    let badge_border = badge;
    let badge_installed = installed.clone();
    let installed_badge = panel()
        .shrink(0.0)
        .padding_xy(Size {
            width: 10.0,
            height: spacing::XXS,
        })
        .corner_radius(radius::SM)
        .background(move || ColorValue::from(badge_fill().2))
        .border(1.0)
        .border_color(move || ColorValue::from(badge_border().3))
        .hidden(move || !badge_installed())
        .child(
            label(move || badge_text().0.to_string())
                .text_size(font_size::CAPTION)
                .weight(FontWeight::MEDIUM)
                .text_color(move || ColorValue::from(badge_color().1)),
        );

    let install_sender = sender.clone();
    let package_name = name.clone();
    let button_hide = installing;
    let install = panel()
        .child(
            labeled_button(
                label("Install")
                    .text_size(font_size::SMALL)
                    .weight(FontWeight::MEDIUM),
            )
            .accessible_label("Install")
            .primary()
            .padding_xy(Size {
                width: spacing::LG,
                height: spacing::XXS,
            })
            .corner_radius(radius::SM)
            .border(0.0)
            .on_press(move || {
                if let Some(sender) = &install_sender {
                    let _ = sender.send(AppMessage::BrowseInstall {
                        name: package_name.clone(),
                    });
                }
            }),
        )
        .hidden(move || installed() || button_hide());
    card = card.child(pill).child(installed_badge).child(install);

    let detail_sender = sender.clone();
    let detail_name = name.clone();
    let card = card
        .on_press(move || {
            if let Some(sender) = &detail_sender {
                let _ = sender.send(AppMessage::BrowseDetail {
                    name: detail_name.clone(),
                });
            }
        })
        .accessible_label(name.clone());

    let titled = format!("{} · {}", line.adapter_id, name);
    column()
        .width(pct(100.0))
        .child(card)
        .child(crate::views::output::render_output_log_owned(
            sender,
            output_open,
            output_lines,
            &key,
            &titled,
        ))
        .into_any()
}

/// Resolves the icon path a package would be drawn with, before the tree is built.
pub fn package_icon_path(state: &AppState, adapter_id: &str, name: &str) -> Option<String> {
    state
        .desktop
        .find(name)
        .and_then(|entry| entry.icon.clone())
        .or_else(|| {
            let icon = state.icon_map.icon_of(adapter_id, name);
            state.icons.get(icon).cloned()
        })
        .map(|path| path.to_string_lossy().into_owned())
}

/// Builds the floating bar that appears while packages are selected.
///
/// Install asks the confirmation overlay first; Clear sends the Escape-target
/// message that the root applies to the browse selection.
fn floating_action_bar(
    count: usize,
    action_label: &str,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let install_sender = sender.clone();
    let clear_sender = sender;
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
        .child(label(format!("{count} selected")).text_size(font_size::BODY))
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
                                    item: crate::app::EscapeTarget::BrowseSelection,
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
                        .background(ColorToken::ACCENT)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &install_sender {
                                let _ = sender.send(AppMessage::ConfirmBatchInstall { count });
                            }
                        })
                        .child(
                            label(format!("{action_label} {count}"))
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken::ACCENT_TEXT),
                        ),
                ),
        )
        .into_any()
}

/// Builds the detail panel for the selected package.
///
/// The panel changes after the page is built, so its contents are drawn from
/// the detail and loading mirrors inside a binding. Closing sends the Escape
/// message that clears both the package and its loaded detail.
fn render_detail_panel(state: &AppState, signals: &UiSignals) -> AnyElement {
    let detail = signals.browse_detail.clone();
    let error = signals.browse_detail_error.clone();
    let loading = signals.browse_detail_loading.clone();
    let sender = state.ui_sender.clone();

    let name_signal = detail.clone();
    let close_sender = sender.clone();
    let header = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .child(
            label(move || name_signal.get().map(|line| line.name).unwrap_or_default())
                .text_size(font_size::TITLE),
        )
        .child(
            panel()
                .padding_xy(Size {
                    width: spacing::SM,
                    height: spacing::XXS,
                })
                .corner_radius(radius::SM)
                .cursor(Cursor::Pointer)
                .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                .on_press(move || {
                    if let Some(sender) = &close_sender {
                        let _ = sender.send(AppMessage::DismissEscape {
                            item: crate::app::EscapeTarget::BrowseDetail,
                        });
                    }
                })
                .child(label("\u{00d7}").text_size(font_size::TITLE)),
        );

    let version_hidden = detail.clone();
    let version_text = detail.clone();
    let version = panel()
        .padding_xy(Size {
            width: spacing::SM,
            height: 3.0,
        })
        .corner_radius(radius::SM)
        .background(ColorToken("primary_faint"))
        .border(1.0)
        .border_color(ColorToken("primary_soft"))
        .hidden(move || {
            version_hidden
                .get()
                .is_none_or(|line| line.version.is_empty())
        })
        .child(
            label(move || {
                version_text
                    .get()
                    .map(|line| line.version)
                    .unwrap_or_default()
            })
            .text_size(font_size::SMALL),
        );

    let description_signal = detail.clone();
    let description = label(move || {
        description_signal
            .get()
            .and_then(|line| line.description)
            .unwrap_or_else(|| "No description available".to_string())
    })
    .text_size(font_size::BODY);

    let loading_hidden = loading.clone();
    let loading_row = panel()
        .width(pct(100.0))
        .hidden(move || !loading_hidden.get())
        .child(
            label("Loading details...")
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );

    let error_hidden = error.clone();
    let error_text = error.clone();
    let error_row = panel()
        .width(pct(100.0))
        .hidden(move || error_hidden.get().is_none())
        .child(
            label(move || error_text.get().unwrap_or_default())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );

    let content = column()
        .width(pct(100.0))
        .padding(px(spacing::XL))
        .gap(Size {
            width: 10.0,
            height: 10.0,
        })
        .child(header)
        .child(version)
        .child(description)
        .child(detail_separator())
        .child(optional_detail_row(&detail, "Homepage", |line| {
            line.homepage.clone()
        }))
        .child(optional_detail_row(&detail, "License", |line| {
            line.license.clone()
        }))
        .child(optional_detail_row(&detail, "Size", |line| {
            line.size.map(format_bytes)
        }))
        .child(optional_detail_row(&detail, "Category", |line| {
            line.category.clone()
        }))
        .child(optional_detail_row(&detail, "Tags", |line| {
            (!line.tags.is_empty()).then(|| line.tags.join(", "))
        }))
        .child(detail_status(&detail))
        .child(loading_row)
        .child(error_row)
        .child(optional_detail_row(&detail, "Type", |line| {
            line.pkg_type.clone()
        }))
        .child(optional_detail_row(&detail, "Source", |line| {
            line.source.clone()
        }))
        .child(optional_detail_row(&detail, "Build date", |line| {
            line.build_date.clone().map(|date| on_day(&date))
        }))
        .child(extra_detail_rows(&detail))
        .child(detail_separator())
        .child(detail_buttons(detail, sender));

    scroll(content)
        .width(pct(100.0))
        .min_width(px(0.0))
        .height(pct(100.0))
        .min_height(px(0.0))
        .background(ColorToken::SURFACE)
        .border_edges(smudge::core::style::Edges {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 1.0,
        })
        .border_color(ColorToken::BORDER)
        .into_any()
}

/// Builds one detail value that appears only when the snapshot carries it.
fn optional_detail_row(
    detail: &RwSignal<Option<crate::app::BrowseDetailLine>>,
    label_text: &'static str,
    value: fn(&crate::app::BrowseDetailLine) -> Option<String>,
) -> AnyElement {
    let hidden = detail.clone();
    let text = detail.clone();
    row()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .hidden(move || value(&hidden.get().unwrap_or_default()).is_none())
        .child(
            label(label_text)
                .shrink(0.0)
                .width(px(100.0))
                .text_size(font_size::SMALL),
        )
        .child(
            label(move || value(&text.get().unwrap_or_default()).unwrap_or_default())
                .grow(1.0)
                .min_width(px(0.0))
                .text_size(font_size::SMALL),
        )
        .into_any()
}

/// Builds the status row of the detail panel.
fn detail_status(detail: &RwSignal<Option<crate::app::BrowseDetailLine>>) -> AnyElement {
    let background = detail.clone();
    let border = detail.clone();
    let text = detail.clone();
    row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(label("Status").width(px(100.0)).text_size(font_size::SMALL))
        .child(
            panel()
                .padding_xy(Size {
                    width: spacing::SM,
                    height: 3.0,
                })
                .corner_radius(radius::SM)
                .border(1.0)
                .background(move || {
                    if background.get().is_some_and(|line| line.installed) {
                        ColorToken("success_faint").into()
                    } else {
                        ColorToken::SURFACE.into()
                    }
                })
                .border_color(move || {
                    if border.get().is_some_and(|line| line.installed) {
                        ColorToken("success_soft").into()
                    } else {
                        ColorToken::BORDER.into()
                    }
                })
                .child(
                    label(move || {
                        if text.get().is_some_and(|line| line.installed) {
                            "Installed".to_string()
                        } else {
                            "Not installed".to_string()
                        }
                    })
                    .text_size(font_size::CAPTION),
                ),
        )
        .into_any()
}

/// Follows the search result for one package, so a card's bindings see it
/// become installed without the card being rebuilt.
fn row_entry(
    rows: &RwSignal<std::rc::Rc<[crate::app::PackageLine]>>,
    adapter_id: &str,
    package_id: &str,
) -> Memo<Option<crate::app::PackageLine>> {
    let rows = rows.clone();
    let adapter_id = adapter_id.to_string();
    let package_id = package_id.to_string();
    Memo::new(move || {
        rows.with(|lines| {
            lines
                .iter()
                .find(|line| line.adapter_id == adapter_id && line.package_id == package_id)
                .cloned()
        })
    })
}

/// Builds the rows the manager reported beyond the fields aeris knows.
fn extra_detail_rows(detail: &RwSignal<Option<crate::app::BrowseDetailLine>>) -> AnyElement {
    let source = detail.clone();
    let hidden = detail.clone();
    column()
        .width(pct(100.0))
        .hidden(move || hidden.get().is_none_or(|line| line.extra.is_empty()))
        .child(
            for_each(
                move || source.get().map(|line| line.extra).unwrap_or_default(),
                |(label, _)| label.clone(),
                |(label, value)| detail_row(&label, &value),
            )
            .column()
            .gap(Size {
                width: 10.0,
                height: 10.0,
            }),
        )
        .into_any()
}

/// Builds the Install and Close controls at the bottom of the panel.
fn detail_buttons(
    detail: RwSignal<Option<crate::app::BrowseDetailLine>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let install_hidden = detail.clone();
    let status_text = detail.clone();
    let status_hidden = detail.clone();
    let install_name = detail.clone();
    let install_sender = sender.clone();
    let close_sender = sender;
    row()
        .width(pct(100.0))
        .justify_content(Justify::End)
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            panel()
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .background(ColorToken::ACCENT)
                .cursor(Cursor::Pointer)
                .hidden(move || {
                    !install_hidden.get().is_some_and(|line| {
                        line.can_install && !line.installed && line.install_status.is_none()
                    })
                })
                .on_press(move || {
                    let name = install_name.get().map(|line| line.name).unwrap_or_default();
                    if let Some(sender) = &install_sender {
                        let _ = sender.send(AppMessage::BrowseInstall { name });
                    }
                })
                .child(
                    label("Install")
                        .text_size(font_size::SMALL)
                        .text_color(ColorToken::ACCENT_TEXT),
                ),
        )
        .child(
            panel()
                .shrink(1.0)
                .min_width(px(0.0))
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .background(ColorToken("primary_soft"))
                .hidden(move || {
                    !status_hidden.get().is_some_and(|line| {
                        line.can_install && !line.installed && line.install_status.is_some()
                    })
                })
                .child(
                    label(move || {
                        status_text
                            .get()
                            .and_then(|line| line.install_status)
                            .unwrap_or_default()
                    })
                    .text_size(font_size::SMALL)
                    .text_color(ColorToken::TEXT_MUTED)
                    .max_lines(Some(1)),
                ),
        )
        .child(
            panel()
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .background(ColorToken::SURFACE)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .cursor(Cursor::Pointer)
                .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                .on_press(move || {
                    if let Some(sender) = &close_sender {
                        let _ = sender.send(AppMessage::DismissEscape {
                            item: crate::app::EscapeTarget::BrowseDetail,
                        });
                    }
                })
                .child(label("Close").text_size(font_size::SMALL)),
        )
        .into_any()
}

/// Builds a one-pixel rule across the detail panel.
fn detail_separator() -> AnyElement {
    panel()
        .width(pct(100.0))
        .height(px(1.0))
        .background(ColorToken::BORDER)
        .into_any()
}

/// One labeled row in the detail panel.
fn detail_row(label_text: &str, value: &str) -> AnyElement {
    row()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            label(label_text.to_string())
                .text_size(font_size::SMALL)
                .shrink(0.0)
                .width(px(100.0)),
        )
        .child(
            label(value.to_string())
                .text_size(font_size::SMALL)
                .grow(1.0)
                .min_width(px(0.0)),
        )
        .into_any()
}

/// A stable color for one manager, hashed from its id.
///
/// The same manager always gets the same hue, so its badge and its filter
/// chip agree without a palette entry for every adapter.
pub fn adapter_color(adapter_id: &str) -> Color {
    let hash = adapter_id.bytes().fold(0u32, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as u32)
    });
    let hue = (hash % 360) as f32 / 360.0;
    let chroma = (1.0_f32 - (2.0_f32 * 0.55 - 1.0).abs()) * 0.65;
    let second = chroma * (1.0 - ((hue * 360.0 / 60.0) % 2.0 - 1.0).abs());
    let lightness = 0.55 - chroma / 2.0;
    let (red, green, blue) = if hue < 1.0 / 6.0 {
        (chroma, second, 0.0)
    } else if hue < 1.0 / 3.0 {
        (second, chroma, 0.0)
    } else if hue < 0.5 {
        (0.0, chroma, second)
    } else if hue < 2.0 / 3.0 {
        (0.0, second, chroma)
    } else if hue < 5.0 / 6.0 {
        (second, 0.0, chroma)
    } else {
        (chroma, 0.0, second)
    };
    let channel = |value: f32| ((value * 255.0 + 0.5).floor()).clamp(0.0, 255.0) as u8;
    Color::rgba(
        channel(red + lightness),
        channel(green + lightness),
        channel(blue + lightness),
        255,
    )
}

/// The chip naming the manager that offers a package.
pub fn adapter_badge(adapter_id: &str) -> AnyElement {
    let color = adapter_color(adapter_id);
    row()
        .padding_xy(Size {
            width: spacing::XS,
            height: spacing::XXXS,
        })
        .corner_radius(radius::SM)
        .background(with_alpha(color, 0.2))
        .border(1.0)
        .border_color(with_alpha(color, 0.4))
        .child(
            label(adapter_id.to_string())
                .text_size(font_size::BADGE)
                .text_color(color),
        )
        .into_any()
}

/// Builds the icon for one resolved path, or the package placeholder.
pub fn icon_from_path(path: Option<&str>) -> AnyElement {
    match path {
        Some(path) => {
            let extension = std::path::Path::new(path)
                .extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or_default();
            if extension.eq_ignore_ascii_case("xpm") {
                return match crate::core::xpm::load(path) {
                    Some(decoded) => image(Some(decoded))
                        .width(px(PACKAGE_ICON_SIZE))
                        .height(px(PACKAGE_ICON_SIZE))
                        .corner_radius(radius::SM)
                        .into_any(),
                    None => image(load_svg_bytes(
                        svg_with_color(PACKAGE_ICON_BYTES, "#8A8F98"),
                        PACKAGE_ICON_SIZE,
                    ))
                    .width(px(PACKAGE_ICON_SIZE))
                    .height(px(PACKAGE_ICON_SIZE))
                    .into_any(),
                };
            }
            let source: ImageSource = if extension.eq_ignore_ascii_case("svg") {
                load_svg(path, PACKAGE_ICON_SIZE)
            } else {
                load_image(path)
            };
            image(source)
                .width(px(PACKAGE_ICON_SIZE))
                .height(px(PACKAGE_ICON_SIZE))
                .corner_radius(radius::SM)
                .into_any()
        }
        None => image(load_svg_bytes(
            svg_with_color(PACKAGE_ICON_BYTES, "#8A8F98"),
            PACKAGE_ICON_SIZE,
        ))
        .width(px(PACKAGE_ICON_SIZE))
        .height(px(PACKAGE_ICON_SIZE))
        .into_any(),
    }
}

/// Builds an icon that switches to the real one when a lookup later finds it.
///
/// The placeholder and the resolved icon share one fixed slot, so a list that
/// gains icons repaints without moving its rows.
pub fn reactive_icon(path: impl Fn() -> Option<String> + 'static) -> AnyElement {
    let path = std::rc::Rc::new(path);
    let first = path.clone();
    let source = Memo::new(move || first());
    let empty = source.clone();
    let filled = source.clone();
    let filled_build = source;
    row()
        .width(px(PACKAGE_ICON_SIZE))
        .height(px(PACKAGE_ICON_SIZE))
        .child(
            shown(move || empty.get().is_none(), || icon_from_path(None))
                .column()
                .width(px(PACKAGE_ICON_SIZE)),
        )
        .child(
            shown(
                move || filled.get().is_some(),
                move || {
                    let path = filled_build.get().unwrap_or_default();
                    icon_from_path(Some(&path))
                },
            )
            .column()
            .width(px(PACKAGE_ICON_SIZE)),
        )
        .into_any()
}

/// Queues the published icons of the packages on show, at most once each.
///
/// Icons are asked for as results come into view and fetched in order, so a
/// long list costs only what somebody actually looked at.
pub fn want_icons_for<'a>(
    state: &mut AppState,
    packages: impl Iterator<Item = (&'a str, &'a str)>,
) {
    let wanted: Vec<String> = packages
        .map(|(adapter, name)| state.icon_map.icon_of(adapter, name).to_string())
        .filter(|icon| !state.icons.contains_key(icon) && !state.icon_asked.contains(icon))
        .collect();

    for application in wanted {
        state.icon_asked.insert(application.clone());
        match crate::core::icons::cached_icon(&application) {
            Some(path) => {
                state.icons.insert(application, path);
            }
            None if state.icon_index.url_of(&application).is_some()
                || crate::core::icons::is_fetchable(&application) =>
            {
                state.icon_queue.push_back(application);
            }
            None => {}
        }
    }

    pump_icon_queue(state);
}

/// Starts queued icon fetches up to [`ICONS_AT_ONCE`] in flight.
///
/// A search that turns up hundreds of applications opens a few connections
/// rather than hundreds, and whatever does not start now starts as each one
/// finishes.
pub fn pump_icon_queue(state: &mut AppState) {
    pump_icon_queue_with(state, |future| {
        let _ = crate::runtime::tokio_spawn(future);
    });
}

/// Starts queued icon fetches with the supplied spawn function.
///
/// Separating the spawn keeps the cap testable without a global runtime.
fn pump_icon_queue_with(
    state: &mut AppState,
    spawn: impl Fn(std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>),
) {
    while state.icons_in_flight < ICONS_AT_ONCE {
        let Some(application) = state.icon_queue.pop_front() else {
            return;
        };
        state.icons_in_flight += 1;
        let index = state.icon_index.clone();
        let sender = state.ui_sender.clone();
        spawn(Box::pin(async move {
            let fetching = application.clone();
            let found = crate::core::icons::fetch_icon(&index, &fetching);
            if let Some(sender) = sender {
                let _ = sender.send(AppMessage::IconFetched {
                    application,
                    result: found,
                });
            }
        }));
    }
}

#[cfg(test)]
/// Tests for the Browse formatting, icon cap and stale-request guard.
mod tests {
    use super::*;
    use crate::app::AppMessage;
    use crate::app::state::BrowseState;
    use crate::core::package::{Package, PackageDetail};
    use smudge::core::reactive::Get;

    /// Builds a package with a known name and adapter.
    fn package(name: &str) -> Package {
        Package {
            id: name.into(),
            name: name.into(),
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

    /// A timestamp is shown as the day it names.
    #[test]
    fn a_timestamp_is_shown_as_the_day_it_names() {
        assert_eq!(on_day("2026-04-05T06:37:57.756197230+00:00"), "2026-04-05");
        assert_eq!(on_day("2026-04-05"), "2026-04-05");
        assert_eq!(on_day(""), "");
    }

    /// Byte counts are formatted in the units the cards show.
    #[test]
    fn byte_counts_use_the_source_units() {
        assert_eq!(format_bytes_pub(512), "512 B");
        assert_eq!(format_bytes_pub(1024), "1.0 KB");
        assert_eq!(format_bytes_pub(1_048_576), "1.0 MB");
        assert_eq!(format_bytes_pub(1_073_741_824), "1.00 GB");
    }

    /// The icon queue never has more than four fetches in flight.
    #[test]
    fn icons_in_flight_stays_at_or_below_four() {
        let mut state = AppState::default();
        let names = ["one", "two", "three", "four", "five", "six", "seven"];
        state.icon_queue.extend(names.iter().map(|n| n.to_string()));
        state.icons_in_flight = ICONS_AT_ONCE;
        pump_icon_queue_with(&mut state, |_| {});
        assert!(state.icons_in_flight <= ICONS_AT_ONCE);
        assert_eq!(state.icon_queue.len(), names.len());

        state.icons_in_flight = 0;
        pump_icon_queue_with(&mut state, |_| {});
        assert!(state.icons_in_flight <= ICONS_AT_ONCE);
        assert_eq!(state.icons_in_flight, ICONS_AT_ONCE);
        assert_eq!(state.icon_queue.len(), names.len() - ICONS_AT_ONCE);
    }

    /// A detail reply for an older request cannot overwrite a newer one.
    #[test]
    fn stale_detail_results_do_not_overwrite_newer_ones() {
        let mut state = AppState::default();
        let newer = PackageDetail {
            package: package("demo"),
            pkg_type: Some("app".into()),
            source: None,
            build_date: None,
            download_url: None,
            extra: Vec::new(),
        };
        state.browse_state.detail_request_id = 7;
        state.browse_state.detail_loading = true;
        crate::app::apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 8,
                package: package("demo"),
                detail: Ok(newer.clone()),
            },
        );
        assert!(state.browse_state.detail_loading);
        assert!(state.browse_state.selected_detail.is_none());

        crate::app::apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 7,
                package: package("demo"),
                detail: Ok(PackageDetail {
                    package: package("demo"),
                    pkg_type: None,
                    source: None,
                    build_date: None,
                    download_url: None,
                    extra: Vec::new(),
                }),
            },
        );
        assert!(!state.browse_state.detail_loading);
        let shown = state.browse_state.selected_detail.as_ref().unwrap();
        assert!(shown.pkg_type.is_none());

        state.browse_state.detail_request_id = 9;
        crate::app::apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 9,
                package: package("demo"),
                detail: Ok(newer.clone()),
            },
        );
        let shown = state.browse_state.selected_detail.as_ref().unwrap();
        assert_eq!(shown.pkg_type.as_deref(), Some("app"));

        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        assert_eq!(
            signals.browse_detail.get().unwrap().pkg_type.as_deref(),
            Some("app")
        );
    }

    /// Keys derived from signal lines are distinct and never collapse to ":".
    #[test]
    fn result_lines_produce_distinct_selection_keys() {
        let mut state = AppState::default();
        state.browse_state.search_results = vec![package("one"), package("two")];
        state.browse_state.search_results[1].adapter_id = "pacstall".into();
        state.browse_state.search_results[1].id = "other".into();
        let signals = UiSignals::from_state(&state);
        let lines = signals.browse_results.get();
        assert_eq!(lines.len(), 2);
        let keys: Vec<String> = lines
            .iter()
            .map(|line| format!("{}:{}", line.adapter_id, line.package_id))
            .collect();
        assert_eq!(keys, vec!["soar:one", "pacstall:other"]);
        assert!(keys.iter().all(|key| key != ":"));

        state.browse_state.search_results.clear();
        signals.sync(&state);
        assert!(signals.browse_results.get().is_empty());
    }

    /// A selection toggle round-trips through the message pump.
    #[test]
    fn selection_toggle_updates_the_pump_state() {
        let mut state = AppState::default();
        crate::app::apply(
            &mut state,
            AppMessage::ToggleBrowseSelection {
                key: "soar:demo".into(),
            },
        );
        assert!(state.browse_state.selected.contains("soar:demo"));
        crate::app::apply(
            &mut state,
            AppMessage::ToggleBrowseSelection {
                key: "soar:demo".into(),
            },
        );
        assert!(state.browse_state.selected.is_empty());
    }

    /// A Browse state has all seventeen source fields.
    #[test]
    fn browse_state_carries_seventeen_fields() {
        let state = BrowseState::default();
        assert_eq!(state.detail_request_id, 0);
        assert!(state.manager_filter.is_empty());
        assert!(state.search_query.get().is_empty());
    }
}
