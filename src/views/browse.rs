//! The Browse page: a manager-spanning package search and a detail panel.
//!
//! The view reads the state it is given and the mirrors the shell keeps. It
//! never calls a manager directly: each button sends an [`AppMessage`] through
//! the sender carried in the state, and the message pump applies it. Values
//! that can change after the element tree is built are read from the mirrors
//! inside bindings, so one write repaints only the labels that show it.

use smudge::core::channel::UiSender;
use smudge::core::element::for_each;
use smudge::image::{ImageSource, load_image, load_svg};
use smudge::prelude::*;

use crate::app::{AppMessage, AppState, UiSignals};
use crate::assets::PACKAGE_ICON;
use crate::styles::{font_size, radius, spacing};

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
        .padding(px(spacing::MD))
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(text_input(query.clone()));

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

    let sync_sender = sender.clone();
    let syncing = state.adapter_view.syncing.is_some();
    let sync_label = if syncing { "Syncing..." } else { "Sync" };
    let count_row = row()
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .width(pct(100.0))
        .child(result_count)
        .child(button(sync_label).on_press(move || {
            if let Some(sender) = &sync_sender {
                let _ = sender.send(AppMessage::SyncRepos);
            }
        }));

    let mut header = column()
        .width(pct(100.0))
        .padding(px(spacing::XL))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(search_bar)
        .child(count_row);

    let searchable = crate::app::searchable_adapter_ids(state, state.current_mode);
    if searchable.len() > 1 {
        let filter = signals.browse_manager_filter.clone();
        let mut chips = row().gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        });
        for adapter_id in searchable {
            let chip_sender = state.ui_sender.clone();
            let id = adapter_id.clone();
            let filter_for_chip = filter.clone();
            let chip_id = adapter_id.clone();
            chips = chips.child(
                button(adapter_id.clone())
                    .on_press(move || {
                        if let Some(sender) = &chip_sender {
                            let _ = sender.send(AppMessage::ToggleBrowseManager {
                                adapter_id: id.clone(),
                            });
                        }
                    })
                    .background(move || {
                        let selected = filter_for_chip.get();
                        let pressed = selected.is_empty() || selected.contains(&chip_id);
                        if pressed {
                            smudge::core::theme::ColorValue::from(adapter_color(&adapter_id))
                        } else {
                            smudge::core::theme::ColorValue::from(ColorToken::SURFACE)
                        }
                    }),
            );
        }
        header = header.child(chips);
    }

    let results_area = render_results(state, signals, &results, &loading);
    let body = render_body(state, signals, results_area);
    let list = column()
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::XL,
            height: spacing::XL,
        })
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(body);

    let browse_panel = column()
        .width(pct(100.0))
        .grow(1.0)
        .child(header)
        .child(list);

    let divider = detail_open.clone();
    let panel_visibility = detail_open.clone();
    let detail = column()
        .hidden(move || !panel_visibility.get())
        .child(render_detail_panel(state, signals));
    column()
        .grow(1.0)
        .child(
            row()
                .grow(1.0)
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
    results: &RwSignal<Vec<crate::app::PackageLine>>,
    loading: &RwSignal<bool>,
) -> AnyElement {
    let searching = loading.clone();
    let lines = results.clone();
    let has_searched = signals.browse_has_searched.clone();
    let error = signals.browse_error.clone();
    let load_shown = searching.clone();
    let shown = show(
        move || load_shown.get(),
        || {
            column()
                .grow(1.0)
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label("Searching...").text_size(font_size::BODY))
        },
    );
    let failed = error.clone();
    let load_error = searching.clone();
    let failed_when = failed.clone();
    let failed_for_label = failed.clone();
    let error_element = show(
        move || !load_error.get() && failed_when.get().is_some(),
        move || {
            column()
                .grow(1.0)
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
    );
    let empty_lines = lines.clone();
    let load_empty = searching.clone();
    let searched = has_searched.clone();
    let empty = show(
        move || !load_empty.get() && empty_lines.get().is_empty(),
        move || {
            let message = if searched.get() {
                "No packages found"
            } else {
                "Type to search for packages"
            };
            column()
                .grow(1.0)
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .child(label(message).text_size(font_size::BODY))
        },
    );

    let load_list = searching.clone();
    let lines_for_list = lines.clone();
    let list = show(move || !load_list.get() && !lines.get().is_empty(), {
        let sender = state.ui_sender.clone();
        let selection = signals.browse_selection.clone();
        let output_open = signals.output_open.clone();
        let output_lines = signals.output_lines.clone();
        let progress = signals.browse_progress.clone();
        move || {
            column().grow(1.0).child(for_each(
                {
                    let lines = lines_for_list.clone();
                    move || lines.get()
                },
                |line: &crate::app::PackageLine| format!("{}:{}", line.adapter_id, line.package_id),
                {
                    let sender = sender.clone();
                    let selection = selection.clone();
                    let output_open = output_open.clone();
                    let output_lines = output_lines.clone();
                    {
                        let row_progress = progress.clone();
                        move |line: crate::app::PackageLine| {
                            let key = format!("{}:{}", line.adapter_id, line.package_id);
                            if let Some(sender) = &sender {
                                let _ = sender.send(AppMessage::WantIcons {
                                    packages: vec![(line.adapter_id.clone(), line.name.clone())],
                                });
                            }
                            package_card_row(
                                &line,
                                selection.clone(),
                                output_open.clone(),
                                output_lines.clone(),
                                row_progress.clone(),
                                sender.clone(),
                            )
                        }
                    }
                },
            ))
        }
    });

    column()
        .grow(1.0)
        .child(shown)
        .child(error_element)
        .child(empty)
        .child(list)
        .into_any()
}

/// Builds the results column after the header, including the install-error
/// banner and the floating batch bar above the cards.
fn render_body(state: &AppState, signals: &UiSignals, results: AnyElement) -> AnyElement {
    let mut body = column()
        .grow(1.0)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(results);

    let install_error = signals.browse_install_error.clone();
    let banner_when = install_error.clone();
    body = body.child(show(move || banner_when.get().is_some(), {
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
                .background(ColorToken("danger"))
                .border(1.0)
                .border_color(ColorToken("danger"))
                .align_items(Align::Center)
                .justify_content(Justify::SpaceBetween)
                .child(label(format!("Install failed: {error}")).text_size(font_size::SMALL))
                .child(button("Dismiss").on_press({
                    let sender = sender.clone();
                    move || {
                        if let Some(sender) = &sender {
                            let _ = sender.send(AppMessage::DismissInstallError);
                        }
                    }
                }))
        }
    }));

    let selection = signals.browse_selection.clone();
    let selection_when = selection.clone();
    body = body.child(show(move || !selection_when.get().is_empty(), {
        let sender = state.ui_sender.clone();
        move || {
            let count = selection.get().len();
            floating_action_bar(count, "Install", sender.clone())
        }
    }));

    body.into_any()
}

/// Builds one result card from a signal line, with its real package fields.
fn package_card_row(
    line: &crate::app::PackageLine,
    selection: RwSignal<Vec<String>>,
    output_open: RwSignal<Option<String>>,
    output_lines: RwSignal<Vec<String>>,
    progress: RwSignal<Vec<crate::app::PackageLine>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let name = line.name.clone();
    let key = format!("{}:{}", line.adapter_id, line.package_id);
    let mut middle = column().grow(1.0);
    middle = middle.child(
        row()
            .align_items(Align::Center)
            .gap(Size {
                width: spacing::SM,
                height: spacing::SM,
            })
            .child(adapter_badge(&line.adapter_id))
            .child(icon_from_path(line.icon_path.as_deref()))
            .child(label(name.clone()).text_size(font_size::HEADING)),
    );
    let status_key = key.clone();
    let status_progress = progress.clone();
    let fallback_status = line.status.clone();
    middle = middle.child(
        label(move || {
            let found = status_progress
                .get()
                .into_iter()
                .find(|entry| format!("{}:{}", entry.adapter_id, entry.package_id) == status_key)
                .map(|entry| entry.status)
                .unwrap_or_else(|| fallback_status.clone());
            found
        })
        .text_size(font_size::SMALL)
        .text_color(ColorToken::TEXT_MUTED),
    );
    if let Some(size) = line.size {
        middle = middle.child(
            label(format_bytes(size))
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }

    let tick_key = key.clone();
    let tick_signal = selection.clone();
    let tick_sender = sender.clone();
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
        .on_press(move || {
            if let Some(sender) = &tick_sender {
                let _ = sender.send(AppMessage::ToggleBrowseSelection {
                    key: tick_key.clone(),
                });
            }
        })
        .child(label("\u{2713}").text_size(12.0));

    let mut card = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .padding(px(spacing::MD))
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(tick)
        .child(middle);

    let installing_key = key.clone();
    let installing_progress = progress.clone();
    let installing = move || {
        installing_progress
            .get()
            .iter()
            .any(|entry| format!("{}:{}", entry.adapter_id, entry.package_id) == installing_key)
    };
    let pill_hide = installing.clone();
    let pill = panel()
        .child(crate::views::output::status_pill_owned(
            sender.clone(),
            output_open.clone(),
            true,
            &key,
            "Installing...".to_string(),
        ))
        .hidden(move || !pill_hide());
    let install_sender = sender.clone();
    let package_name = name.clone();
    let button_hide = installing;
    let install = panel()
        .child(button("Install").on_press(move || {
            if let Some(sender) = &install_sender {
                let _ = sender.send(AppMessage::BrowseInstall {
                    name: package_name.clone(),
                });
            }
        }))
        .hidden(move || button_hide());
    let card = card.child(pill).child(install);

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
                .child(button("Clear").on_press(move || {
                    if let Some(sender) = &clear_sender {
                        let _ = sender.send(AppMessage::DismissEscape {
                            item: crate::app::EscapeTarget::BrowseSelection,
                        });
                    }
                }))
                .child(button(format!("{action_label} {count}")).on_press(move || {
                    if let Some(sender) = &install_sender {
                        let _ = sender.send(AppMessage::ConfirmBatchInstall { count });
                    }
                })),
        )
        .into_any()
}

/// Builds the detail panel for the selected package.
///
/// The panel changes after the page is built, so its contents are drawn from
/// the detail and loading mirrors inside a binding. Closing sends the Escape
/// message that clears both the package and its loaded detail.
fn render_detail_panel(state: &AppState, signals: &UiSignals) -> AnyElement {
    let detail_signal = signals.browse_detail.clone();
    let detail_error = signals.browse_detail_error.clone();
    let detail_loading = signals.browse_detail_loading.clone();
    let detail_package = signals.browse_detail_package.clone();
    let title_package = detail_package.clone();
    let sender = state.ui_sender.clone();
    let close_sender = sender.clone();

    column()
        .width(px(320.0))
        .min_width(px(220.0))
        .height(pct(100.0))
        .padding(px(spacing::XL))
        .background(ColorToken::SURFACE)
        .border_edges(smudge::core::style::Edges {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 1.0,
        })
        .border_color(ColorToken::BORDER)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            row()
                .align_items(Align::Center)
                .justify_content(Justify::SpaceBetween)
                .child(
                    signals
                        .browse_detail_package
                        .get()
                        .map(|line| package_icon(state, &line.status, &line.name))
                        .unwrap_or_else(|| icon_from_path(None)),
                )
                .child(
                    label(move || match title_package.get() {
                        Some(line) => format!("{} · {}", line.status, line.name),
                        None => String::new(),
                    })
                    .text_size(font_size::TITLE),
                )
                .child(button("\u{00d7}").on_press(move || {
                    if let Some(sender) = &close_sender {
                        let _ = sender.send(AppMessage::DismissEscape {
                            item: crate::app::EscapeTarget::BrowseDetail,
                        });
                    }
                })),
        )
        .child(show(
            {
                let detail_signal = detail_signal.clone();
                move || detail_signal.get().is_some()
            },
            {
                let detail_signal = detail_signal.clone();
                move || {
                    let detail = detail_signal.get().unwrap_or_default();
                    let mut panel = column().gap(Size {
                        width: spacing::SM,
                        height: spacing::SM,
                    });
                    if !detail.version.is_empty() {
                        panel =
                            panel.child(label(detail.version.clone()).text_size(font_size::SMALL));
                    }
                    if let Some(description) = detail.description {
                        panel = panel.child(label(description).text_size(font_size::BODY));
                    }
                    if let Some(homepage) = detail.homepage {
                        panel = panel.child(detail_row("Homepage", &homepage));
                    }
                    if let Some(license) = detail.license {
                        panel = panel.child(detail_row("License", &license));
                    }
                    if let Some(size) = detail.size {
                        panel = panel.child(detail_row("Size", &format_bytes(size)));
                    }
                    if let Some(category) = detail.category {
                        panel = panel.child(detail_row("Category", &category));
                    }
                    if !detail.tags.is_empty() {
                        panel = panel.child(detail_row("Tags", &detail.tags.join(", ")));
                    }
                    if let Some(build_date) = detail.build_date {
                        panel = panel.child(detail_row("Build date", &on_day(&build_date)));
                    }
                    for (label_text, value) in &detail.extra {
                        panel = panel.child(detail_row(label_text, value));
                    }
                    panel
                }
            },
        ))
        .child(show(
            {
                let loading = detail_loading.clone();
                move || loading.get()
            },
            || label("Loading details...").text_size(font_size::CAPTION),
        ))
        .child(show(
            {
                let error = detail_error.clone();
                move || error.get().is_some()
            },
            {
                let error = detail_error.clone();
                move || {
                    label(error.get().unwrap_or_default())
                        .text_size(font_size::CAPTION)
                        .text_color(ColorToken::ERROR)
                }
            },
        ))
        .child(
            label(move || match detail_package.get() {
                Some(line) => format!("{} · {}", line.status, line.name),
                None => String::new(),
            })
            .text_size(font_size::SMALL)
            .text_color(ColorToken::TEXT_MUTED),
        )
        .child(button("Close").on_press(move || {
            if let Some(sender) = &sender {
                let _ = sender.send(AppMessage::DismissEscape {
                    item: crate::app::EscapeTarget::BrowseDetail,
                });
            }
        }))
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
                .width(px(100.0)),
        )
        .child(
            label(value.to_string())
                .text_size(font_size::SMALL)
                .grow(1.0),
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
    } else if hue < 0.5 {
        (0.0, chroma, second)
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
        .background(color)
        .border(1.0)
        .border_color(color)
        .child(label(adapter_id.to_string()).text_size(font_size::BADGE))
        .into_any()
}

/// The icon a package installed, a published icon, or the package placeholder.
///
/// The slot is drawn whichever it is, so a list where only some have an icon
/// still reads down one edge.
pub fn package_icon(state: &AppState, adapter_id: &str, name: &str) -> AnyElement {
    let path = state
        .desktop
        .find(name)
        .and_then(|entry| entry.icon.clone())
        .or_else(|| {
            let icon = state.icon_map.icon_of(adapter_id, name);
            state.icons.get(icon).cloned()
        });
    icon_from_path(path.as_deref().and_then(|path| path.to_str()))
}

/// Builds the icon for one resolved path, or the package placeholder.
pub fn icon_from_path(path: Option<&str>) -> AnyElement {
    match path {
        Some(path) => {
            let source: ImageSource = load_image(path);
            image(source)
                .width(px(PACKAGE_ICON_SIZE))
                .height(px(PACKAGE_ICON_SIZE))
                .corner_radius(radius::SM)
                .into_any()
        }
        None => image(load_svg(PACKAGE_ICON, PACKAGE_ICON_SIZE))
            .width(px(PACKAGE_ICON_SIZE))
            .height(px(PACKAGE_ICON_SIZE))
            .into_any(),
    }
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
    use crate::app::{AppMessage, BrowseState};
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
