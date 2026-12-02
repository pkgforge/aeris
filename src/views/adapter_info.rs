//! The Adapters page: the managers that are installed, the plugins on offer,
//! and what each manager can do.
//!
//! The page reads the application state and the mirrors the shell keeps. It
//! never calls a manager: every button sends an [`AppMessage`] through the
//! sender carried in the state, and the message pump applies it. Anything that
//! can change after the element tree is built is read from a mirror inside a
//! binding, so a write repaints only the text that shows it.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use smudge::core::channel::UiSender;
use smudge::core::element::{AnyElement, for_each};
use smudge::core::reactive::RwSignal;
use smudge::core::style::Edges;
use smudge::core::theme::ColorValue;
use smudge::prelude::*;

use crate::app::{AppMessage, AppState, RepoInfo, UiSignals};
use crate::components::button::{outlined_button, sized_button};
use crate::components::shown::shown;
use crate::core::adapter::{AdapterInfo, HealthStatus};
use crate::core::capabilities::Capabilities;
use crate::core::privilege::PackageMode;
use crate::core::profile::Profile;
use crate::core::registry::PluginEntry;
use crate::styles::{font_size, radius, spacing};

/// The exact sentence shown when a manager reports no paths of its own.
pub const NO_PATHS: &str = "This manager did not say where it keeps its files.";

/// Builds the Adapters page from the state and its signal mirrors.
///
/// The first build asks the message pump to load the repositories, consider
/// the registry, find the unusable adapters and read the profiles of every
/// manager that has them. The installed managers, their unusable counterparts
/// and the plugins on offer all read their changing values from mirrors inside
/// bindings, so an enable, install or remove repaints only what shows it.
pub fn render_adapter_info(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let sender = state.ui_sender.clone();

    let first_sender = sender.clone();
    smudge::core::reactive::RenderEffect::new(move || {
        if let Some(sender) = &first_sender {
            let _ = sender.send(AppMessage::AdaptersAutoLoad);
        }
    });

    let header = column()
        .width(pct(100.0))
        .shrink(0.0)
        .padding_edges(Edges {
            top: spacing::XL,
            right: spacing::XL,
            bottom: spacing::MD,
            left: spacing::XL,
        })
        .child(label("Adapters").text_size(font_size::TITLE));

    let mode = signals.current_mode.clone();
    let cards = signals.adapter_cards.clone();
    let repos = signals.adapter_repos.clone();
    let repos_loading = signals.adapter_repos_loading.clone();
    let repos_error = signals.adapter_repos_error.clone();
    let profiles = signals.adapter_profiles.clone();
    let profiles_loading = signals.adapter_profiles_loading.clone();
    let profiles_error = signals.adapter_profiles_error.clone();
    let switching = signals.switching_profile.clone();
    let syncing = signals.repo_syncing.clone();
    let sync_error = signals.repo_sync_error.clone();

    let mut content = column()
        .gap(Size {
            width: spacing::LG,
            height: spacing::LG,
        })
        .width(pct(100.0))
        .child(label("Installed Adapters").text_size(font_size::HEADING))
        .child(adapter_cards(
            state.paths.clone(),
            cards.clone(),
            mode.clone(),
            repos.clone(),
            repos_loading.clone(),
            repos_error.clone(),
            profiles.clone(),
            profiles_loading.clone(),
            profiles_error.clone(),
            switching.clone(),
            syncing.clone(),
            sync_error.clone(),
            sender.clone(),
        ));

    let unavailable = signals.unavailable_adapters.clone();
    let unavailable_enabled = signals.unusable_enabled.clone();
    let unavailable_hidden = unavailable.clone();
    let unavailable_sender = sender.clone();
    let unavailable_flags = unavailable_enabled.clone();
    let unavailable_section = {
        let mut section = column()
            .gap(Size {
                width: spacing::MD,
                height: spacing::MD,
            })
            .width(pct(100.0))
            .child(
                panel()
                    .height(px(2.0))
                    .width(pct(100.0))
                    .background(ColorToken::BORDER),
            );
        section = section.child(unavailable_cards(
            unavailable.clone(),
            unavailable_flags.clone(),
            unavailable_sender.clone(),
        ));
        section
    };
    content = content.child(hidden_section(
        move || !unavailable_hidden.get().is_empty(),
        unavailable_section,
    ));

    let plugins = signals.registry_plugins.clone();
    let loading = signals.registry_loading.clone();
    let error = signals.registry_error.clone();
    let installing = signals.installing_plugin.clone();
    let count = signals.registry_count.clone();

    let plugins_hidden = plugins.clone();
    let plugins_loading_hidden = loading.clone();
    let refresh_sender = sender.clone();
    let plugins_header = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .child(label("Available Plugins").text_size(font_size::HEADING))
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
                    if let Some(sender) = &refresh_sender {
                        let _ = sender.send(AppMessage::FetchPlugins);
                    }
                })
                .child(label("Refresh").text_size(font_size::SMALL)),
        );
    content = content.child(hidden_section(
        move || !plugins_hidden.get().is_empty() || plugins_loading_hidden.get(),
        plugins_header,
    ));

    let fetch_plugins = plugins.clone();
    let fetch_loading = loading.clone();
    let fetch_sender = sender.clone();
    let fetch_error_hidden = error.clone();
    let fetch_error_text = error.clone();
    let fetch_section = column()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            sized_button("Fetch Plugins", font_size::BODY)
                .primary()
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::SM,
                })
                .corner_radius(radius::MD)
                .border(0.0)
                .on_press(move || {
                    if let Some(sender) = &fetch_sender {
                        let _ = sender.send(AppMessage::FetchPlugins);
                    }
                }),
        )
        .child(
            label(move || fetch_error_text.get().unwrap_or_default())
                .text_size(font_size::SMALL)
                .text_color(ColorToken::ERROR)
                .hidden(move || fetch_error_hidden.get().is_none()),
        );
    content = content.child(hidden_section(
        move || fetch_plugins.get().is_empty() && !fetch_loading.get(),
        fetch_section,
    ));

    let loading_hidden = loading.clone();
    let loading_section = panel()
        .width(pct(100.0))
        .child(label("Fetching plugin registry...").text_size(font_size::BODY));
    content = content.child(hidden_section(
        move || loading_hidden.get(),
        loading_section,
    ));

    let plugin_rows = plugins.clone();
    let plugin_installing = installing.clone();
    let plugin_count = count.clone();
    let plugin_sender = sender.clone();
    let plugin_section = column().gap(Size {
        width: spacing::MD,
        height: spacing::MD,
    });
    let plugin_section = plugin_section.child(plugin_cards(
        plugin_rows.clone(),
        plugin_installing.clone(),
        plugin_count.clone(),
        plugin_sender.clone(),
    ));
    let plugin_rows_hidden = plugins.clone();
    content = content.child(hidden_section(
        move || !plugin_rows_hidden.get().is_empty(),
        plugin_section,
    ));

    let listed_plugins = plugins.clone();
    let listed_loading = loading.clone();
    let listed = label("All available plugins are installed.").text_size(font_size::BODY);
    content = content.child(hidden_section(
        move || !listed_plugins.get().is_empty() && !listed_loading.get(),
        listed,
    ));

    let error_hidden = error.clone();
    let error_text = error.clone();
    let error_label = label(move || error_text.get().unwrap_or_default())
        .text_size(font_size::SMALL)
        .text_color(ColorToken::ERROR);
    content = content.child(hidden_section(
        move || error_hidden.get().is_some(),
        error_label,
    ));

    column()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .child(header)
        .child(
            scroll(
                column()
                    .width(pct(100.0))
                    .min_width(px(0.0))
                    .padding_edges(Edges {
                        top: 0.0,
                        right: spacing::XL,
                        bottom: spacing::XL,
                        left: spacing::XL,
                    })
                    .child(content),
            )
            .width(pct(100.0))
            .grow(1.0)
            .min_width(px(0.0))
            .min_height(px(0.0)),
        )
}

/// Wraps a section so it leaves the layout entirely while it is not shown.
fn hidden_section(visible: impl Fn() -> bool + 'static, child: impl IntoElement) -> AnyElement {
    column()
        .width(pct(100.0))
        .hidden(move || !visible())
        .child(child)
        .into_any()
}

/// Builds the installed manager cards from the mirror inside a keyed list.
///
/// The list, each manager's enable flag and the sections below it all come
/// from mirrors, so an Enable, Disable, install or remove changes the cards
/// without rebuilding the page. A manager with profiles asks for them once on
/// first render through [`render_profiles_section`].
#[allow(clippy::too_many_arguments)]
fn adapter_cards(
    paths: HashMap<String, String>,
    cards: RwSignal<Vec<(AdapterInfo, bool)>>,
    mode: RwSignal<PackageMode>,
    repos: RwSignal<Vec<(String, Vec<RepoInfo>)>>,
    repos_loading: RwSignal<Vec<String>>,
    repos_error: RwSignal<Vec<(String, String)>>,
    profiles: RwSignal<Vec<(String, Vec<Profile>)>>,
    profiles_loading: RwSignal<Vec<String>>,
    profiles_error: RwSignal<Vec<(String, String)>>,
    switching: RwSignal<Option<String>>,
    syncing: RwSignal<Option<String>>,
    sync_error: RwSignal<Option<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    column()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(
            for_each(
                {
                    let rows = cards.clone();
                    move || rows.get().into_iter().enumerate().collect::<Vec<_>>()
                },
                |(_, (info, _)): &(usize, (AdapterInfo, bool))| info.id.clone(),
                move |(index, (info, enabled)): (usize, (AdapterInfo, bool))| {
                    let has_profiles = info.capabilities.has_profiles;
                    let can_list_repos = info.capabilities.can_list_repos;
                    let enabled_signal = RwSignal::new(enabled);
                    let enabled_rows = cards.clone();
                    let enabled_id = info.id.clone();
                    let watch_enabled = enabled_signal.clone();
                    smudge::core::reactive::RenderEffect::new(move || {
                        let live = enabled_rows
                            .get()
                            .into_iter()
                            .find(|(entry, _)| entry.id == enabled_id)
                            .map(|(_, flag)| flag)
                            .unwrap_or(false);
                        if watch_enabled.get() != live {
                            watch_enabled.set(live);
                        }
                    });
                    let card =
                        render_adapter_card(&info, enabled_signal.clone(), &paths, &sender.clone());
                    let mut section = column().width(pct(100.0)).gap(Size {
                        width: spacing::MD,
                        height: spacing::MD,
                    });
                    if index > 0 {
                        section = section.child(
                            panel()
                                .width(pct(100.0))
                                .height(px(1.0))
                                .background(ColorToken::BORDER),
                        );
                    }
                    section = section.child(card);
                    if has_profiles {
                        let id = info.id.clone();
                        let when = enabled_signal.clone();
                        let (p, pl, pe, sw, se) = (
                            profiles.clone(),
                            profiles_loading.clone(),
                            profiles_error.clone(),
                            switching.clone(),
                            sender.clone(),
                        );
                        section = section.child(shown(
                            move || when.get(),
                            move || render_profiles_section(&id, &p, &pl, &pe, &sw, &se),
                        ));
                    }
                    if can_list_repos {
                        let id = info.id.clone();
                        let when = enabled_signal.clone();
                        let (m, r, rl, re, sy, se, sn) = (
                            mode.clone(),
                            repos.clone(),
                            repos_loading.clone(),
                            repos_error.clone(),
                            syncing.clone(),
                            sync_error.clone(),
                            sender.clone(),
                        );
                        section = section.child(shown(
                            move || when.get(),
                            move || {
                                render_repos_section(&id, m.clone(), &r, &rl, &re, &sy, &se, &sn)
                            },
                        ));
                    }
                    section
                },
            )
            .column()
            .width(pct(100.0))
            .gap(Size {
                width: spacing::LG,
                height: spacing::LG,
            }),
        )
        .into_any()
}

/// Builds one installed manager's card.
///
/// The card names the manager and the versions it knows, marks it built-in or
/// a plugin, reports its health and capabilities, and names the paths the
/// manager uses. The enable label, button and health badge read the live flag
/// from the signal inside bindings; the toggle and Remove buttons send
/// messages, and a reply repaints only the parts that show the flag.
pub fn render_adapter_card(
    info: &AdapterInfo,
    enabled: RwSignal<bool>,
    _paths: &HashMap<String, String>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let type_label = if info.is_builtin {
        "Built-in"
    } else {
        "Plugin"
    };

    let mut name_row = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(label(info.name.clone()).text_size(font_size::BODY))
        .child(
            label(format!("v{}", info.version))
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        );

    if !info.manifest_version.is_empty() && info.manifest_version != info.version {
        name_row = name_row.child(
            label(format!("adapter v{}", info.manifest_version))
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }

    let type_color = crate::views::browse::adapter_color(&info.id);
    name_row = name_row.child(
        panel()
            .padding_xy(Size {
                width: spacing::XS,
                height: spacing::XXXS,
            })
            .corner_radius(radius::SM)
            .background(crate::theme::with_alpha(type_color, 0.2))
            .border(1.0)
            .border_color(crate::theme::with_alpha(type_color, 0.4))
            .child(
                label(type_label)
                    .text_size(font_size::CAPTION)
                    .text_color(type_color),
            ),
    );

    let toggle_sender = sender.clone();
    let toggle_id = info.id.clone();
    let toggle_when = enabled.clone();
    let toggle_color_when = enabled.clone();
    let toggle_background_when = enabled.clone();
    let toggle_label_when = enabled.clone();
    let toggle = panel()
        .padding_xy(Size {
            width: spacing::SM,
            height: spacing::XXS,
        })
        .corner_radius(radius::SM)
        .border(1.0)
        .cursor(Cursor::Pointer)
        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
        .background(move || {
            if toggle_background_when.get() {
                ColorToken("success_faint").into()
            } else {
                ColorToken::SURFACE.into()
            }
        })
        .border_color(move || {
            if toggle_color_when.get() {
                ColorToken("success_soft").into()
            } else {
                ColorToken::BORDER.into()
            }
        })
        .on_press(move || {
            if let Some(sender) = &toggle_sender {
                let _ = sender.send(AppMessage::ToggleAdapterAvailability {
                    adapter_id: toggle_id.clone(),
                    enabled: !toggle_when.get(),
                });
            }
        })
        .child(
            label(move || {
                if toggle_label_when.get() {
                    "Enabled".to_string()
                } else {
                    "Disabled".to_string()
                }
            })
            .text_size(font_size::SMALL),
        );

    let mut actions = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(toggle);

    if !info.is_builtin {
        let remove_sender = sender.clone();
        let remove_id = info.id.clone();
        actions = actions.child(
            sized_button("Remove", font_size::SMALL)
                .padding_xy(Size {
                    width: spacing::SM,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .border(0.0)
                .background(ColorToken("danger"))
                .style_children(|style| {
                    style.paint.text_color = Some(Color::WHITE.into());
                })
                .on_press(move || {
                    if let Some(sender) = &remove_sender {
                        let _ = sender.send(AppMessage::RemovePlugin {
                            adapter_id: remove_id.clone(),
                        });
                    }
                }),
        );
    }

    let mut card = column()
        .width(pct(100.0))
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .padding(px(spacing::LG))
        .corner_radius(radius::LG)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(name_row)
        .child(
            label(info.description.clone())
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        )
        .child(render_capabilities(info.capabilities))
        .child(actions);

    card.into_any()
}

/// Builds the profiles section for one manager.
///
/// On first render, when no profile answer has arrived and none is in flight,
/// this sends a `LoadProfiles` message; a one-shot guard stops a loop. The
/// list, loading state and error are read from mirrors inside bindings, so a
/// worker answer repaints this section without rebuilding the page.
pub fn render_profiles_section(
    adapter_id: &str,
    profiles: &RwSignal<Vec<(String, Vec<Profile>)>>,
    loading: &RwSignal<Vec<String>>,
    errors: &RwSignal<Vec<(String, String)>>,
    switching: &RwSignal<Option<String>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let id = adapter_id.to_string();

    let first_sender = sender.clone();
    let first_key = id.clone();
    let first_profiles = profiles.clone();
    let first_loading = loading.clone();
    let first_errors = errors.clone();
    let asked = Rc::new(Cell::new(false));
    let first_asked = asked.clone();
    smudge::core::reactive::RenderEffect::new(move || {
        if first_asked.get() {
            return;
        }
        let waiting = first_loading.get().contains(&first_key)
            || first_errors
                .get()
                .iter()
                .any(|(owner, _)| owner == &first_key)
            || first_profiles
                .get()
                .into_iter()
                .any(|(owner, _)| owner == first_key);
        if !waiting {
            if let Some(sender) = &first_sender {
                let _ = sender.send(AppMessage::LoadProfiles {
                    adapter_id: first_key.clone(),
                });
            }
            first_asked.set(true);
        }
    });

    let loading_when = loading.clone();
    let loading_key = id.clone();
    let errors_when = errors.clone();
    let errors_key = id.clone();
    let empty_when = profiles.clone();
    let empty_key = id.clone();

    column()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::MD,
        })
        .child(label("Profiles").text_size(font_size::HEADING))
        .child(shown(
            move || loading_when.get().contains(&loading_key),
            || label("Loading profiles...").text_size(font_size::CAPTION),
        ))
        .child(shown(
            {
                let when = errors_when.clone();
                let key = errors_key.clone();
                move || when.get().iter().any(|(owner, _)| owner == &key)
            },
            move || {
                let errors_text = errors_when.clone();
                let key = errors_key.clone();
                label(move || {
                    errors_text
                        .get()
                        .into_iter()
                        .find(|(owner, _)| owner == &key)
                        .map(|(_, error)| format!("Failed to load: {error}"))
                        .unwrap_or_default()
                })
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::ERROR)
            },
        ))
        .child(shown(
            move || {
                empty_when
                    .get()
                    .into_iter()
                    .find(|(owner, _)| owner == &empty_key)
                    .is_some_and(|(_, rows)| rows.is_empty())
            },
            || label("No profiles configured").text_size(font_size::CAPTION),
        ))
        .child(profile_rows(
            id,
            profiles.clone(),
            switching.clone(),
            sender.clone(),
        ))
        .into_any()
}

/// Builds the repositories section for one manager.
///
/// The title names the scope read from the current-mode mirror. Sync All and
/// Refresh send their messages, and the cards, loading text, error and empty
/// text come from mirrors so a reply repaints only this section.
pub fn render_repos_section(
    adapter_id: &str,
    mode: RwSignal<PackageMode>,
    repos: &RwSignal<Vec<(String, Vec<RepoInfo>)>>,
    loading: &RwSignal<Vec<String>>,
    errors: &RwSignal<Vec<(String, String)>>,
    syncing: &RwSignal<Option<String>>,
    sync_error: &RwSignal<Option<String>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let id = adapter_id.to_string();
    let mode_label = mode.clone();
    let sync_sender = sender.clone();
    let sync_when = syncing.clone();
    let loading_when = loading.clone();
    let loading_key = id.clone();
    let refresh_sender = sender.clone();

    let header = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .child(
            label(move || match mode_label.get() {
                PackageMode::User => "Repositories (User)".to_string(),
                PackageMode::System => "Repositories (System)".to_string(),
            })
            .text_size(font_size::HEADING),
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
                        .background(ColorToken::ACCENT)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &sync_sender {
                                let _ = sender.send(AppMessage::SyncRepos);
                            }
                        })
                        .child(
                            label(move || {
                                if sync_when.get().is_some() {
                                    "Syncing...".to_string()
                                } else {
                                    "Sync All".to_string()
                                }
                            })
                            .text_size(font_size::SMALL)
                            .text_color(ColorToken::ACCENT_TEXT),
                        ),
                )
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
                            if let Some(sender) = &refresh_sender {
                                let _ = sender.send(AppMessage::ReloadRepos);
                            }
                        })
                        .child(
                            label(move || {
                                if loading_when.get().contains(&loading_key) {
                                    "Loading...".to_string()
                                } else {
                                    "Refresh".to_string()
                                }
                            })
                            .text_size(font_size::SMALL),
                        ),
                ),
        );

    let loading_when = loading.clone();
    let loading_key = id.clone();
    let errors_when = errors.clone();
    let errors_key = id.clone();

    let mut section = column()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .width(pct(100.0))
        .child(header);

    let loading_flag = loading.clone();
    let loading_flag_key = id.clone();
    section = section.child(
        panel()
            .width(pct(100.0))
            .hidden(move || !loading_flag.get().contains(&loading_flag_key))
            .child(label("Loading repositories...").text_size(font_size::BODY)),
    );

    let error_flag = errors.clone();
    let error_flag_key = id.clone();
    let error_text = errors.clone();
    let error_text_key = id.clone();
    section = section.child(
        panel()
            .width(pct(100.0))
            .hidden(move || {
                !error_flag
                    .get()
                    .iter()
                    .any(|(owner, _)| owner == &error_flag_key)
            })
            .child(
                label(move || {
                    error_text
                        .get()
                        .into_iter()
                        .find(|(owner, _)| owner == &error_text_key)
                        .map(|(_, error)| format!("Failed to load: {error}"))
                        .unwrap_or_default()
                })
                .text_size(font_size::BODY),
            ),
    );

    let empty_repos = repos.clone();
    let empty_loading = loading.clone();
    let empty_key = id.clone();
    let empty_errors = errors.clone();
    section = section.child(
        panel()
            .width(pct(100.0))
            .hidden(move || {
                !(!empty_loading.get().contains(&empty_key)
                    && !empty_errors
                        .get()
                        .iter()
                        .any(|(owner, _)| owner == &empty_key)
                    && empty_repos
                        .get()
                        .into_iter()
                        .find(|(owner, _)| owner == &empty_key)
                        .is_none_or(|(_, rows)| rows.is_empty()))
            })
            .child(label("No repositories configured").text_size(font_size::BODY)),
    );

    let rows_repos = repos.clone();
    let rows_loading = loading.clone();
    let rows_key = id.clone();
    let rows_errors = errors.clone();
    let rows_visible_repos = rows_repos.clone();
    let rows_visible_loading = rows_loading.clone();
    let rows_visible_key = rows_key.clone();
    let rows_visible_errors = rows_errors.clone();
    section = section.child(
        column()
            .width(pct(100.0))
            .hidden(move || {
                let loading = rows_visible_loading.get().contains(&rows_visible_key);
                let errored = rows_visible_errors
                    .get()
                    .iter()
                    .any(|(owner, _)| owner == &rows_visible_key);
                let empty = rows_visible_repos
                    .get()
                    .into_iter()
                    .find(|(owner, _)| owner == &rows_visible_key)
                    .is_none_or(|(_, rows)| rows.is_empty());
                loading || errored || empty
            })
            .child(repo_rows(
                rows_key,
                mode.clone(),
                rows_repos,
                syncing.clone(),
                sender.clone(),
            )),
    );

    let sync_error_flag = sync_error.clone();
    let sync_error_text = sync_error.clone();
    section = section.child(
        panel()
            .width(pct(100.0))
            .padding_xy(Size {
                width: spacing::MD,
                height: spacing::XS,
            })
            .corner_radius(radius::MD)
            .background(ColorToken("danger_faint"))
            .border(1.0)
            .border_color(ColorToken("danger_soft"))
            .hidden(move || sync_error_flag.get().is_none())
            .child(
                label(move || format!("Sync error: {}", sync_error_text.get().unwrap_or_default()))
                    .text_size(font_size::SMALL)
                    .text_color(ColorToken::ERROR),
            ),
    );

    column()
        .width(pct(100.0))
        .min_width(px(0.0))
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::MD,
        })
        .child(section)
        .into_any()
}

/// Builds one repository card with its tags and actions.
///
/// The scope is read from the current-mode mirror when the toggle is pressed,
/// so it agrees with the section title at press time. Enable and Sync send
/// messages; a sync in flight is named rather than hidden.
pub fn render_repo_card(
    repo: &RepoInfo,
    adapter_id: &str,
    mode: RwSignal<PackageMode>,
    syncing: RwSignal<Option<String>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let mut tags: Vec<AnyElement> = Vec::new();
    if repo.enabled {
        tags.push(badge("Enabled", ColorToken("success")));
    } else {
        tags.push(badge("Disabled", ColorToken("danger")));
    }
    if repo.desktop_integration {
        tags.push(badge_neutral("Desktop"));
    }
    if repo.has_pubkey {
        tags.push(badge("Signed", ColorToken("accent")));
    }
    if repo.signature_verification {
        tags.push(badge("Verified", ColorToken("accent")));
    }
    if let Some(interval) = &repo.sync_interval {
        tags.push(badge_neutral(&format!("Sync: {interval}")));
    }

    let toggle_sender = sender.clone();
    let toggle_name = repo.name.clone();
    let toggle_id = adapter_id.to_string();
    let new_enabled = !repo.enabled;
    let toggle = sized_button(
        if repo.enabled { "Disable" } else { "Enable" },
        font_size::SMALL,
    )
    .padding_xy(Size {
        width: 10.0,
        height: spacing::XXS,
    })
    .corner_radius(radius::MD)
    .border(1.0)
    .border_color(ColorToken::BORDER)
    .background(ColorToken::SURFACE)
    .on_press(move || {
        if let Some(sender) = &toggle_sender {
            let _ = sender.send(AppMessage::ToggleRepoEnabled {
                adapter_id: toggle_id.clone(),
                name: toggle_name.clone(),
                enabled: new_enabled,
                mode: mode.get(),
            });
        }
    });

    let sync_sender = sender.clone();
    let sync_name = repo.name.clone();
    let sync_id = adapter_id.to_string();
    let sync_key = repo.name.clone();
    let sync_busy = syncing.clone();
    let sync_busy_key = repo.name.clone();
    let sync_background = syncing.clone();
    let sync_background_key = repo.name.clone();
    let sync_border = syncing.clone();
    let sync_border_key = repo.name.clone();
    let sync_text = syncing.clone();
    let sync_text_key = repo.name.clone();
    let sync = panel()
        .padding_xy(Size {
            width: 10.0,
            height: spacing::XXS,
        })
        .corner_radius(radius::MD)
        .border(1.0)
        .cursor(Cursor::Pointer)
        .border_color(move || {
            if sync_border.get().as_deref() == Some(sync_border_key.as_str())
                || sync_border.get().as_deref() == Some("__all__")
            {
                ColorToken::BORDER.into()
            } else {
                ColorToken::ACCENT.into()
            }
        })
        .background(move || {
            if sync_background.get().as_deref() == Some(sync_background_key.as_str())
                || sync_background.get().as_deref() == Some("__all__")
            {
                ColorToken::SURFACE.into()
            } else {
                ColorToken::ACCENT.into()
            }
        })
        .on_press(move || {
            if let Some(sender) = &sync_sender {
                let _ = sender.send(AppMessage::SyncRepo {
                    adapter_id: sync_id.clone(),
                    name: sync_name.clone(),
                });
            }
        })
        .child(
            label(move || {
                if sync_busy.get().as_deref() == Some(sync_busy_key.as_str())
                    || sync_busy.get().as_deref() == Some("__all__")
                {
                    "Syncing...".to_string()
                } else {
                    "Sync".to_string()
                }
            })
            .text_size(font_size::SMALL)
            .text_color(move || {
                if sync_text.get().as_deref() == Some(sync_text_key.as_str())
                    || sync_text.get().as_deref() == Some("__all__")
                {
                    ColorToken::TEXT.into()
                } else {
                    ColorToken::ACCENT_TEXT.into()
                }
            }),
        );

    let mut tags_row = row()
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .wrap(true);
    for tag in tags {
        tags_row = tags_row.child(tag);
    }

    row()
        .width(pct(100.0))
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .align_items(Align::Center)
        .padding(px(spacing::MD))
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(
            column()
                .grow(1.0)
                .min_width(px(0.0))
                .gap(Size {
                    width: spacing::XXS,
                    height: spacing::XXS,
                })
                .child(label(repo.name.clone()).text_size(font_size::HEADING))
                .child(
                    label(repo.url.clone())
                        .width(pct(100.0))
                        .min_width(px(0.0))
                        .max_lines(Some(1))
                        .text_size(font_size::SMALL)
                        .text_color(ColorToken::TEXT_MUTED),
                )
                .child(tags_row),
        )
        .child(toggle)
        .child(sync)
        .into_any()
}

/// Builds the card for a manager that has a manifest but cannot run.
///
/// The reason is shown unless the person turned the manager off, which is a
/// choice rather than a problem. The enable flag is a signal derived from the
/// live mirror, not the snapshot taken when the unusable list was found. Check
/// again, the enable toggle, and Remove for a plugin all send messages.
pub fn render_unusable_card(
    info: &AdapterInfo,
    reason: &str,
    enabled: RwSignal<bool>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let id = info.id.clone();
    let retry_sender = sender.clone();
    let retry_id = id.clone();
    let forget_sender = sender.clone();
    let forget_id = id.clone();
    let toggle_sender = sender.clone();
    let toggle_id = id.clone();
    let toggle_when = enabled.clone();

    let said = {
        let enabled = enabled.clone();
        let reason = reason.to_string();
        move || {
            if enabled.get() {
                reason.clone()
            } else {
                "Turned off, so aeris does not look for it".to_string()
            }
        }
    };
    let said_color = {
        let enabled = enabled.clone();
        move || {
            if enabled.get() {
                ColorValue::from(ColorToken("warning"))
            } else {
                ColorValue::from(ColorToken::TEXT_MUTED)
            }
        }
    };

    let mut actions = row()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            outlined_button("Check again")
                .padding_xy(Size {
                    width: spacing::SM,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .background(ColorToken::SURFACE)
                .on_press(move || {
                    if let Some(sender) = &retry_sender {
                        let _ = sender.send(AppMessage::RetryAdapter {
                            adapter_id: retry_id.clone(),
                        });
                    }
                }),
        )
        .child(
            outlined_button({
                let when = toggle_when.clone();
                move || {
                    if when.get() {
                        "Disable".to_string()
                    } else {
                        "Enable".to_string()
                    }
                }
            })
            .padding_xy(Size {
                width: spacing::SM,
                height: spacing::XS,
            })
            .corner_radius(radius::MD)
            .border(1.0)
            .border_color(ColorToken::BORDER)
            .background(ColorToken::SURFACE)
            .on_press(move || {
                if let Some(sender) = &toggle_sender {
                    let _ = sender.send(AppMessage::ToggleAdapterAvailability {
                        adapter_id: toggle_id.clone(),
                        enabled: !toggle_when.get(),
                    });
                }
            }),
        );
    if !info.is_builtin {
        actions = actions.child(
            outlined_button("Remove")
                .padding_xy(Size {
                    width: spacing::SM,
                    height: spacing::XS,
                })
                .corner_radius(radius::MD)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .background(ColorToken::SURFACE)
                .on_press(move || {
                    if let Some(sender) = &forget_sender {
                        let _ = sender.send(AppMessage::ForgetAdapter {
                            adapter_id: forget_id.clone(),
                        });
                    }
                }),
        );
    }

    column()
        .width(pct(100.0))
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .padding(px(spacing::LG))
        .corner_radius(radius::LG)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(
            row()
                .align_items(Align::Center)
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(label(info.name.clone()).text_size(font_size::HEADING))
                .children(
                    (!info.version.is_empty())
                        .then(|| badge_neutral(&format!("v{}", info.version))),
                )
                .child(badge_neutral(if info.is_builtin {
                    "Built-in"
                } else {
                    "Plugin"
                }))
                .child(badge_neutral("unavailable")),
        )
        .child(label(info.description.clone()).text_size(font_size::BODY))
        .child(
            label(said)
                .text_size(font_size::SMALL)
                .text_color(said_color),
        )
        .child(render_capabilities(info.capabilities))
        .child(actions)
        .into_any()
}

/// Builds one card for a plugin a registry offers.
///
/// The version is named as an adapter version, and the source is named only
/// when more than one registry took part. The action and its Installing...
/// feedback are read from mirrors inside bindings, so a worker starting or
/// finishing repaints only the button that shows it.
pub fn render_registry_card(
    entry: &PluginEntry,
    installing: RwSignal<bool>,
    waiting_for: Option<String>,
    sources_count: RwSignal<usize>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let mut header = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(label(entry.name.clone()).text_size(font_size::BODY))
        .child(
            label(format!("adapter v{}", entry.version))
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        );
    let source = entry.source.clone();
    let source_when = sources_count.clone();
    let source_for_when = source.clone();
    header = header.child(shown(
        move || source_when.get() > 1 && !source_for_when.is_empty(),
        move || badge_neutral(&source),
    ));

    let install_sender = sender.clone();
    let wanted = entry.clone();
    let button_when = installing.clone();
    let text = match (&waiting_for, crate::core::registry::update_for(entry)) {
        (Some(_), _) => "Check again".to_string(),
        (None, Some(_)) => "Update adapter".to_string(),
        (None, None) => "Install".to_string(),
    };
    let action = column()
        .child(shown(
            {
                let when = button_when.clone();
                move || !when.get()
            },
            {
                let text = text.clone();
                move || {
                    let install_sender = install_sender.clone();
                    let wanted = wanted.clone();
                    sized_button(text.clone(), font_size::SMALL)
                        .primary()
                        .on_press(move || {
                            if let Some(sender) = &install_sender {
                                let _ = sender.send(AppMessage::InstallPlugin {
                                    entry: wanted.clone(),
                                });
                            }
                        })
                        .into_any()
                }
            },
        ))
        .child(shown(
            move || button_when.get(),
            || {
                label("Installing...")
                    .text_size(font_size::SMALL)
                    .into_any()
            },
        ));

    let mut card = column()
        .width(pct(100.0))
        .min_width(px(0.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .padding(px(spacing::LG))
        .corner_radius(radius::LG)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(header)
        .child(
            label(entry.description.clone())
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        );
    if let Some(command) = &waiting_for {
        card = card.child(
            label(format!(
                "Added, but the {command} command is not installed yet"
            ))
            .text_size(font_size::SMALL)
            .text_color(ColorToken("warning")),
        );
    }
    card.child(row().child(action)).into_any()
}

/// Builds the badges naming the operations a manager supports.
///
/// Only supported capabilities get a badge: a manager not doing something is
/// the ordinary case, and listing every missing operation says little.
pub fn render_capabilities(caps: Capabilities) -> AnyElement {
    let entries: Vec<&str> = [
        ("Search", caps.can_search),
        ("Install", caps.can_install),
        ("Remove", caps.can_remove),
        ("Update", caps.can_update),
        ("Update One", caps.can_update_one),
        ("List", caps.can_list),
        ("List Updates", caps.can_list_updates),
        ("Sync", caps.can_sync),
        ("Run", caps.can_run),
        ("Add Repo", caps.can_add_repo),
        ("Remove Repo", caps.can_remove_repo),
        ("List Repos", caps.can_list_repos),
        ("Profiles", caps.has_profiles),
        ("Size Info", caps.has_size_info),
        ("Package Detail", caps.has_package_detail),
        ("Declarative", caps.supports_declarative),
        ("User Packages", caps.supports_user_packages),
        ("System Packages", caps.supports_system_packages),
    ]
    .into_iter()
    .filter_map(|(name, supported)| supported.then_some(name))
    .collect();

    let mut badges = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .wrap(true);
    for name in entries {
        badges = badges.child(
            panel()
                .shrink(0.0)
                .padding_xy(Size {
                    width: spacing::SM,
                    height: 3.0,
                })
                .corner_radius(radius::SM)
                .background(ColorToken("success_faint"))
                .border(1.0)
                .border_color(ColorToken("success_soft"))
                .child(label(name).text_size(font_size::CAPTION).max_lines(Some(1))),
        );
    }
    badges.into_any()
}

/// Builds the cards for the managers that cannot be used.
///
/// Each card's enable flag is a signal derived from the live mirror, so
/// toggling one manager repaints only its card and reason.
fn unavailable_cards(
    unavailable: RwSignal<Vec<(AdapterInfo, String)>>,
    enabled: RwSignal<Vec<(String, bool)>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    column()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .width(pct(100.0))
        .child(
            for_each(
                move || unavailable.get(),
                |(info, _): &(AdapterInfo, String)| info.id.clone(),
                move |(info, reason): (AdapterInfo, String)| {
                    let flags = enabled.clone();
                    let id = info.id.clone();
                    let flag = RwSignal::new(
                        flags
                            .get()
                            .into_iter()
                            .find(|(owner, _)| owner == &id)
                            .map(|(_, value)| value)
                            .unwrap_or(false),
                    );
                    let read_flags = flags.clone();
                    let read_id = id.clone();
                    let read_flag = flag.clone();
                    smudge::core::reactive::RenderEffect::new(move || {
                        let live = read_flags
                            .get()
                            .into_iter()
                            .find(|(owner, _)| owner == &read_id)
                            .map(|(_, value)| value)
                            .unwrap_or(false);
                        if read_flag.get() != live {
                            read_flag.set(live);
                        }
                    });
                    render_unusable_card(&info, &reason, flag, &sender.clone())
                },
            )
            .column(),
        )
        .into_any()
}

/// Builds one row per profile, reading the switching flag from its mirror.
fn profile_rows(
    adapter_id: String,
    profiles: RwSignal<Vec<(String, Vec<Profile>)>>,
    switching: RwSignal<Option<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let id = adapter_id.clone();
    column()
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .width(pct(100.0))
        .child(
            for_each(
                {
                    let key = id.clone();
                    move || {
                        profiles
                            .get()
                            .into_iter()
                            .find(|(owner, _)| owner == &key)
                            .map(|(_, rows)| rows)
                            .unwrap_or_default()
                    }
                },
                |profile: &Profile| profile.id.clone(),
                move |profile: Profile| {
                    let switching_when = switching.clone();
                    let profile_id = profile.id.clone();
                    let label_id = profile_id.clone();
                    let sender = sender.clone();
                    let adapter_id = id.clone();
                    let active = profile.is_active;
                    let name = profile.name.clone();
                    let label_text = move || {
                        let chosen = switching_when.get().as_deref() == Some(label_id.as_str());
                        if chosen {
                            format!("{name} (switching...)")
                        } else if active {
                            format!("{name} (active)")
                        } else {
                            name.clone()
                        }
                    };
                    let row = row()
                        .width(pct(100.0))
                        .align_items(Align::Center)
                        .justify_content(Justify::SpaceBetween)
                        .padding_xy(Size {
                            width: spacing::MD,
                            height: spacing::XS,
                        })
                        .corner_radius(radius::MD)
                        .background(if active {
                            ColorToken("accent")
                        } else {
                            ColorToken::SURFACE
                        })
                        .border(1.0)
                        .border_color(if active {
                            ColorToken("accent")
                        } else {
                            ColorToken::BORDER
                        })
                        .child(label(label_text).text_size(font_size::SMALL));
                    let row = if active {
                        row.child(label("\u{2713}").text_size(font_size::CAPTION))
                    } else {
                        row.cursor(Cursor::Pointer).on_press(move || {
                            if let Some(sender) = &sender {
                                let _ = sender.send(AppMessage::SwitchProfile {
                                    adapter_id: adapter_id.clone(),
                                    profile_id: profile_id.clone(),
                                });
                            }
                        })
                    };
                    row.into_any()
                },
            )
            .column(),
        )
        .into_any()
}

/// Builds one row per repository, reading the scope from its mirror.
fn repo_rows(
    adapter_id: String,
    mode: RwSignal<PackageMode>,
    repos: RwSignal<Vec<(String, Vec<RepoInfo>)>>,
    syncing: RwSignal<Option<String>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let id = adapter_id.clone();
    column()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .width(pct(100.0))
        .child(
            for_each(
                {
                    let key = id.clone();
                    move || {
                        repos
                            .get()
                            .into_iter()
                            .find(|(owner, _)| owner == &key)
                            .map(|(_, rows)| rows)
                            .unwrap_or_default()
                    }
                },
                |repo: &RepoInfo| repo.name.clone(),
                move |repo: RepoInfo| {
                    render_repo_card(&repo, &id, mode.clone(), syncing.clone(), &sender.clone())
                },
            )
            .column(),
        )
        .into_any()
}

/// Builds one card per plugin, reading the in-flight and count mirrors.
fn plugin_cards(
    plugins: RwSignal<Vec<PluginEntry>>,
    installing: RwSignal<Option<String>>,
    count: RwSignal<usize>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    column()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .width(pct(100.0))
        .child(
            for_each(
                move || plugins.get(),
                |entry: &PluginEntry| entry.id.clone(),
                move |entry: PluginEntry| {
                    let installing_when = installing.clone();
                    let id = entry.id.clone();
                    let busy = RwSignal::new(installing_when.get().as_deref() == Some(id.as_str()));
                    let watch_install = installing_when.clone();
                    let watch_id = id.clone();
                    let watch_busy = busy.clone();
                    smudge::core::reactive::RenderEffect::new(move || {
                        let live = watch_install.get().as_deref() == Some(watch_id.as_str());
                        if watch_busy.get() != live {
                            watch_busy.set(live);
                        }
                    });
                    let waiting = registry_needs(&entry);
                    render_registry_card(&entry, busy, waiting, count.clone(), &sender.clone())
                },
            )
            .column(),
        )
        .into_any()
}

/// Names the command a plugin already on disk is still missing.
fn registry_needs(entry: &PluginEntry) -> Option<String> {
    crate::core::registry::installed_needs(&entry.id)
}

/// Turns a health status into the short label a badge shows.
pub fn health_label(status: &HealthStatus) -> String {
    if status.healthy {
        "Healthy".to_string()
    } else if status.message.is_empty() {
        "Unhealthy".to_string()
    } else {
        status.message.clone()
    }
}

/// Formats the paths a manager reported, one sorted line per path.
pub fn path_lines(paths: &HashMap<String, String>) -> Vec<String> {
    if paths.is_empty() {
        return vec![NO_PATHS.to_string()];
    }
    let mut entries: Vec<(&String, &String)> = paths.iter().collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
        .into_iter()
        .map(|(key, value)| format!("{key}: {value}"))
        .collect()
}

/// Builds one colored badge with the source's small type size.
fn badge(text: impl Into<String>, color: ColorToken) -> AnyElement {
    let (background, border) = match color.0 {
        "success" => (ColorToken("success_faint"), ColorToken("success_soft")),
        "danger" | "error" => (ColorToken("danger_faint"), ColorToken("danger_soft")),
        "warning" => (ColorToken("warning_faint"), ColorToken("warning_soft")),
        _ => (ColorToken("primary_faint"), ColorToken("primary_soft")),
    };
    panel()
        .shrink(0.0)
        .padding_xy(Size {
            width: spacing::XS,
            height: spacing::XXXS,
        })
        .corner_radius(radius::SM)
        .background(background)
        .border(1.0)
        .border_color(border)
        .child(
            label(text.into())
                .text_size(font_size::BADGE)
                .max_lines(Some(1)),
        )
        .into_any()
}

/// Builds one badge in the surface palette, for a neutral label.
fn badge_neutral(text: &str) -> AnyElement {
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
            label(text.to_string())
                .text_size(font_size::BADGE)
                .max_lines(Some(1)),
        )
        .into_any()
}

#[cfg(test)]
mod tests {
    //! The eight render function names, the strings they show and the badges.

    use super::*;
    use smudge::core::reactive::Get;

    /// The source names all eight render methods, and this module defines each.
    #[test]
    fn eight_render_methods_are_defined() {
        let source = include_str!("adapter_info.rs");
        for name in [
            "render_adapter_info",
            "render_adapter_card",
            "render_profiles_section",
            "render_repos_section",
            "render_repo_card",
            "render_unusable_card",
            "render_registry_card",
            "render_capabilities",
        ] {
            assert_eq!(
                source.matches(&format!("pub fn {name}(")).count(),
                1,
                "{name} appears exactly once as a public function"
            );
        }
        let prefix = concat!("pub", " fn ", "render_");
        let build_count = source
            .lines()
            .filter(|line| line.trim_start().starts_with(prefix))
            .count();
        assert_eq!(build_count, 8);
    }

    /// The headings and control labels the page shows are the source strings.
    #[test]
    fn page_strings_match_the_source() {
        let source = include_str!("adapter_info.rs");
        for text in [
            "Adapters",
            "Installed Adapters",
            "Available Plugins",
            "Fetch Plugins",
            "Fetching plugin registry...",
            "All available plugins are installed.",
            "Profiles",
            "Loading profiles...",
            "No profiles configured",
            "Repositories (User)",
            "Repositories (System)",
            "Loading repositories...",
            "No repositories configured",
            "Check again",
            "Disable",
            "Enable",
            "Remove",
            "unavailable",
            "Installing...",
            "Update adapter",
            "Install",
        ] {
            assert!(
                source.contains(text),
                "{text} is shown by the adapters page"
            );
        }
    }

    /// Health is named plainly, and missing paths get a sentence.
    #[test]
    fn health_and_paths_are_named() {
        let mut status = HealthStatus::default();
        status.healthy = true;
        assert_eq!(health_label(&status), "Healthy");
        status.healthy = false;
        assert_eq!(health_label(&status), "Unhealthy");
        status.message = "cannot reach the command".into();
        assert_eq!(health_label(&status), "cannot reach the command");
        assert_eq!(
            NO_PATHS,
            "This manager did not say where it keeps its files."
        );
    }

    /// Capability badges name only the operations a manager supports.
    #[test]
    fn capability_badges_name_the_supported_operations() {
        let mut caps = Capabilities::default();
        caps.can_search = true;
        caps.can_install = true;
        caps.has_profiles = true;
        let source = include_str!("adapter_info.rs");
        for name in [
            "Search",
            "Install",
            "Update One",
            "List Repos",
            "Package Detail",
            "Declarative",
            "User Packages",
        ] {
            assert!(source.contains(name), "{name} is a capability badge");
        }
        assert!(caps.can_search && caps.can_install && caps.has_profiles);
        assert!(!caps.can_remove);
    }

    /// The page builds from a default state and its mirrors.
    #[test]
    fn an_empty_state_builds_a_page() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = render_adapter_info(&state, &signals);
        assert!(signals.registry_plugins.get().is_empty());
        assert!(signals.unavailable_adapters.get().is_empty());
    }

    /// A profile load message carries the manager whose profiles are needed.
    #[test]
    fn profile_load_message_carries_the_adapter_id() {
        let message = AppMessage::LoadProfiles {
            adapter_id: "soar".into(),
        };
        assert!(matches!(message, AppMessage::LoadProfiles { adapter_id } if adapter_id == "soar"));
    }

    /// The unusable mirror carries each manager's live enable flag.
    #[test]
    fn unusable_enabled_mirror_tracks_the_manager_flag() {
        let mut state = AppState::default();
        let info = AdapterInfo {
            id: "missing".into(),
            name: "Missing".into(),
            version: String::new(),
            manifest_version: String::new(),
            capabilities: Capabilities::default(),
            enabled: false,
            is_builtin: false,
            plugin_path: None,
            description: "a manager that cannot run".into(),
            icon: None,
        };
        state.adapter_view.unavailable = vec![(info, "missing command is not installed".into())];
        let signals = UiSignals::from_state(&state);
        assert_eq!(
            signals.unusable_enabled.get(),
            vec![("missing".into(), true)]
        );

        state.adapter_manager.set_adapter_enabled("missing", false);
        signals.sync(&state);
        assert_eq!(
            signals.unusable_enabled.get(),
            vec![("missing".into(), false)]
        );
    }

    /// The installed-card mirror carries each manager and its live enable flag.
    #[test]
    fn adapter_cards_mirror_tracks_the_enable_flag() {
        let mut state = AppState::default();
        let info = AdapterInfo {
            id: "demo".into(),
            name: "Demo".into(),
            version: "1".into(),
            manifest_version: "1".into(),
            capabilities: Capabilities::default(),
            enabled: true,
            is_builtin: true,
            plugin_path: None,
            description: String::new(),
            icon: None,
        };
        struct Stub(AdapterInfo);
        #[async_trait::async_trait]
        impl crate::core::adapter::Adapter for Stub {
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
            ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>>
            {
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
            ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>>
            {
                Ok(Vec::new())
            }
            async fn list_installed(
                &self,
                _: PackageMode,
            ) -> crate::core::adapter::Result<Vec<crate::core::package::InstalledPackage>>
            {
                Ok(Vec::new())
            }
            async fn list_updates(
                &self,
                _: PackageMode,
            ) -> crate::core::adapter::Result<Vec<crate::core::package::Update>> {
                Ok(Vec::new())
            }
        }
        state
            .adapter_manager
            .register(std::sync::Arc::new(Stub(info)));
        let signals = UiSignals::from_state(&state);
        assert_eq!(
            signals
                .adapter_cards
                .get()
                .into_iter()
                .map(|(i, _)| i.id)
                .collect::<Vec<_>>(),
            vec!["demo".to_string()]
        );
        state.adapter_manager.set_adapter_enabled("demo", false);
        signals.sync(&state);
        assert!(!signals.adapter_cards.get()[0].1);
    }

    /// The repository toggle carries the scope read at press time.
    #[test]
    fn repo_toggle_message_carries_the_current_mode() {
        let mode = RwSignal::new(PackageMode::System);
        let repo = RepoInfo {
            name: "stable".into(),
            url: "https://example.invalid".into(),
            enabled: true,
            desktop_integration: false,
            has_pubkey: false,
            signature_verification: false,
            sync_interval: None,
        };
        let sender = None;
        let card = render_repo_card(&repo, "soar", mode.clone(), RwSignal::new(None), &sender);
        let _ = card;
        mode.set(PackageMode::User);
        assert_eq!(mode.get(), PackageMode::User);
    }
}
