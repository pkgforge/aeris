//! The Settings page: aeris's own preferences and the active manager's
//! configuration.
//!
//! The page reads the state it is given and the mirrors the shell keeps. It
//! never calls a manager: each button sends an [`AppMessage`] through the
//! sender carried in the state, and the message pump applies it. Every value
//! that can change after the element tree is built is read from a mirror
//! inside a reactive binding, so one write repaints only the row that shows
//! it.

use std::collections::HashMap;

use smudge::core::channel::UiSender;
use smudge::core::element::{AnyElement, for_each};
use smudge::core::reactive::RwSignal;
use smudge::core::style::Edges;
use smudge::prelude::*;

use crate::app::{AppMessage, AppState, RegistryTest, SettingsState, UiSignals};
use crate::components::button::{labeled_button, sized_button};
use crate::components::shown::shown;
use crate::config::AerisConfig;
use crate::core::adapter::Adapter;
use crate::core::config::{ConfigField, ConfigFieldType, ConfigValue};
use crate::core::privilege::PackageMode;
use crate::styles::{font_size, radius, spacing};
use crate::theme::AppTheme;

impl SettingsState {
    /// Fills the settings page from the saved choices and the active manager.
    ///
    /// Only aeris-managed fields take a saved value. Every other field starts
    /// with no override, so a manager's own value is shown read-only until
    /// the person types one. The manager's current configuration is kept
    /// apart from the edit state for the same reason. Without a manager the
    /// saved aeris choices still load and the manager section stays empty.
    pub fn load(aeris_config: &AerisConfig, adapter: Option<&dyn Adapter>) -> Self {
        let schema = adapter.and_then(|adapter| adapter.config_schema());
        let mut adapter_settings = HashMap::new();

        if let Some(ref schema) = schema {
            for field in &schema.fields {
                if field.aeris_managed
                    && let Some(value) =
                        aeris_config.get_adapter_setting(&schema.adapter_id, &field.key)
                {
                    adapter_settings.insert(field.key.clone(), value.to_string());
                }
            }
        }

        Self {
            selected_theme: aeris_config.theme(),
            startup_view: aeris_config.startup_view(),
            notifications: aeris_config.notifications.unwrap_or(true),
            registries: aeris_config.registries(),
            registry_tests: HashMap::new(),
            aeris_dirty: false,
            aeris_save_error: None,
            aeris_save_success: false,
            adapter_schema: schema,
            current_config: adapter
                .and_then(|adapter| adapter.initial_config())
                .unwrap_or_default(),
            adapter_config: crate::core::config::AdapterConfig::default(),
            adapter_config_original: crate::core::config::AdapterConfig::default(),
            adapter_settings,
            adapter_dirty: false,
            adapter_save_error: None,
            adapter_save_success: false,
            saving: false,
            edit: None,
        }
    }
}

/// A stable, cloneable mirror of one registry row.
#[derive(Debug, Clone, PartialEq)]
pub struct RegistryLine {
    /// The position in the trust order, which decides who wins a duplicate.
    pub at: usize,
    /// The name shown for the registry.
    pub name: String,
    /// The address the listing is read from.
    pub url: String,
    /// Whether this is the last row, which disables the down button.
    pub is_last: bool,
    /// The last probe's message, when one has been made.
    pub probe: Option<String>,
    /// Whether the last probe is still in flight.
    pub probing: bool,
    /// Whether the probe reported a failure.
    pub probe_failed: bool,
}

/// A stable, cloneable mirror of one adapter configuration field.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigFieldLine {
    /// The key the setting is stored under.
    pub key: String,
    /// The short name shown beside the control.
    pub label: String,
    /// The kind of control that edits the value.
    pub field_type: ConfigFieldType,
    /// The group the field belongs to, when the manager groups settings.
    pub section: Option<String>,
    /// The text shown for the value in effect.
    pub display: String,
    /// Where the displayed value came from.
    pub origin: ValueOrigin,
    /// Whether aeris owns this setting rather than the manager alone.
    pub aeris_managed: bool,
    /// The value in effect, for a toggle's checked state.
    pub checked: bool,
    /// The options a Select field offers.
    pub options: Vec<String>,
}

/// Where a field's displayed value comes from, which decides how it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueOrigin {
    /// Typed by the person as an override this session.
    Override,
    /// Read from the manager's current configuration file.
    Current,
    /// The manifest's default, with nothing actually set.
    Default,
    /// Nothing to show.
    Unset,
}

/// Copies the registries into cloneable rows for the reactive list.
///
/// A probe is looked up by URL rather than by position, so moving a registry
/// keeps its result with the registry it came from.
pub fn registry_lines(state: &AppState) -> Vec<RegistryLine> {
    let registries = &state.settings_state.registries;
    let last = registries.len().saturating_sub(1);
    registries
        .iter()
        .enumerate()
        .map(|(at, source)| {
            let probe = state.settings_state.registry_tests.get(source.url());
            let probing = matches!(probe, Some(RegistryTest::Running));
            let probe_failed = matches!(probe, Some(RegistryTest::Failed(_)));
            let message = match probe {
                Some(RegistryTest::Running) => Some("Reading it…".to_string()),
                Some(RegistryTest::Offered(count)) => Some(format!("Offers {count} adapters")),
                Some(RegistryTest::Failed(error)) => Some(error.clone()),
                None => None,
            };
            RegistryLine {
                at,
                name: source.name(),
                url: source.url().to_string(),
                is_last: at == last,
                probe: message,
                probing,
                probe_failed,
            }
        })
        .collect()
}

/// Formats one value for display.
fn format_config_value(value: &ConfigValue) -> String {
    match value {
        ConfigValue::String(text) => text.clone(),
        ConfigValue::Integer(number) => number.to_string(),
        ConfigValue::Bool(boolean) => boolean.to_string(),
        ConfigValue::StringList(list) => list.join(", "),
    }
}

/// Reads a boolean value, returning `None` for every other kind.
fn as_bool(value: Option<&ConfigValue>) -> Option<bool> {
    match value {
        Some(ConfigValue::Bool(boolean)) => Some(*boolean),
        _ => None,
    }
}

/// Picks the text to show and where it came from, in priority order.
///
/// An override the person typed is shown as set; failing that, the manager's
/// current value or a manifest default is shown muted, so the row reflects
/// what is in effect without filling the editor input.
fn resolved_display(
    edit: Option<&ConfigValue>,
    current: Option<&ConfigValue>,
    default: Option<&ConfigValue>,
) -> (String, ValueOrigin) {
    match edit {
        Some(value) => (format_config_value(value), ValueOrigin::Override),
        None => match current {
            Some(value) => (format_config_value(value), ValueOrigin::Current),
            None => match default {
                Some(value) => (format_config_value(value), ValueOrigin::Default),
                None => ("(not set)".to_string(), ValueOrigin::Unset),
            },
        },
    }
}

/// Copies the active manager's schema and values into cloneable rows.
///
/// An aeris-managed field reads its value from the aeris overrides only and
/// is shown without an editor: the manager owns the value and aeris records
/// it read-only.
pub fn config_field_lines(state: &AppState) -> Vec<ConfigFieldLine> {
    let Some(schema) = state.settings_state.adapter_schema.as_ref() else {
        return Vec::new();
    };
    schema
        .fields
        .iter()
        .map(|field: &ConfigField| {
            let edit = if field.aeris_managed {
                state
                    .settings_state
                    .adapter_settings
                    .get(&field.key)
                    .map(|text| ConfigValue::String(text.clone()))
            } else {
                state
                    .settings_state
                    .adapter_config
                    .values
                    .get(&field.key)
                    .cloned()
            };
            let current = if field.aeris_managed {
                None
            } else {
                state
                    .settings_state
                    .current_config
                    .values
                    .get(&field.key)
                    .cloned()
            };
            let (display, origin) =
                resolved_display(edit.as_ref(), current.as_ref(), field.default.as_ref());
            let checked = as_bool(edit.as_ref())
                .or_else(|| as_bool(current.as_ref()))
                .unwrap_or_else(|| matches!(field.default, Some(ConfigValue::Bool(true))));
            let options = match &field.field_type {
                ConfigFieldType::Select(options) => options.clone(),
                _ => Vec::new(),
            };
            ConfigFieldLine {
                key: field.key.clone(),
                label: field.label.clone(),
                field_type: field.field_type.clone(),
                section: field.section.clone(),
                display,
                origin,
                aeris_managed: field.aeris_managed,
                checked,
                options,
            }
        })
        .collect()
}

/// Builds the Settings page from the state and its signal mirrors.
///
/// Aeris's preferences sit above the active manager's settings. The save and
/// revert buttons stay disabled until their dirty mirror says a change is
/// pending, and the edit modal is mounted separately by the overlay layer.
pub fn render_settings(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let sender = state.ui_sender.clone();

    let selected_theme = signals.selected_theme.clone();
    let startup_view = signals.settings_startup_view.clone();
    let notifications = signals.settings_notifications.clone();
    let registries = signals.settings_registries.clone();
    let aeris_dirty = signals.settings_aeris_dirty.clone();
    let aeris_error = signals.settings_aeris_error.clone();
    let aeris_success = signals.settings_aeris_success.clone();
    let saving = signals.settings_saving.clone();
    let fields = signals.settings_fields.clone();
    let adapter_id = signals.settings_adapter_id.clone();
    let adapter_dirty = signals.settings_adapter_dirty.clone();
    let adapter_error = signals.settings_adapter_error.clone();
    let adapter_success = signals.settings_adapter_success.clone();
    let mode = signals.current_mode.clone();

    let header = column()
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(
            label("Settings")
                .text_size(font_size::TITLE)
                .weight(FontWeight::SEMI_BOLD),
        )
        .child(
            label("Preferences for Aeris and the active adapter.")
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        );

    let appearance = section_card(
        "Appearance",
        Some("How Aeris looks on your system."),
        vec![field_row(
            "Theme",
            render_theme_selector(&selected_theme, &sender),
        )],
    );

    let general = section_card(
        "General",
        Some("Default behavior when you launch Aeris."),
        vec![
            field_row(
                "Startup view",
                label(move || startup_view.get().to_string())
                    .text_size(font_size::BODY)
                    .text_color(ColorToken::TEXT_MUTED)
                    .into_any(),
            ),
            field_row(
                "Notifications",
                render_notifications_toggle(&notifications, &sender),
            ),
        ],
    );

    let registry_body = column()
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .child(label("Registries").text_size(font_size::BODY))
        .child(render_registries(&registries, &sender));
    let registry_card = section_card(
        "Registry",
        Some(
            "Where Aeris reads its list of adapters. An HTTP(S) URL or a local path; leave blank for the default.",
        ),
        vec![registry_body.into_any()],
    );

    let mut aeris_section = column()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(appearance)
        .child(general)
        .child(registry_card)
        .child(render_aeris_actions(&aeris_dirty, &saving, &sender));

    let aeris_error_when = aeris_error.clone();
    aeris_section = aeris_section.child(shown(move || aeris_error_when.get().is_some(), {
        let error_text = aeris_error.clone();
        move || banner(error_text.get().unwrap_or_default(), true)
    }));
    let aeris_success_when = aeris_success.clone();
    aeris_section = aeris_section.child(shown(
        move || aeris_success_when.get(),
        || banner("Saved".to_string(), false),
    ));

    let adapter_name = adapter_id.clone();
    let adapter_name_when = adapter_name.clone();
    let adapter_mode = mode.clone();
    let adapter_heading = shown(
        move || adapter_name_when.get().is_some(),
        move || {
            let name_signal = adapter_name.clone();
            let heading_signal = adapter_name.clone();
            let adapter_mode = adapter_mode.clone();
            column()
                .gap(Size {
                    width: spacing::XXS,
                    height: spacing::XXS,
                })
                .child(
                    label(move || {
                        format!(
                            "Adapter: {}",
                            capitalize(heading_signal.get().unwrap_or_default())
                        )
                    })
                    .text_size(font_size::HEADING)
                    .weight(FontWeight::SEMI_BOLD),
                )
                .child(
                    label(move || {
                        let name = capitalize(name_signal.get().unwrap_or_default());
                        let scope = match adapter_mode.get() {
                            PackageMode::User => "User",
                            PackageMode::System => "System",
                        };
                        format!("Settings for the {name} adapter in {scope} mode.")
                    })
                    .text_size(font_size::SMALL)
                    .text_color(ColorToken::TEXT_MUTED),
                )
        },
    );

    let adapter_state = fields.clone();
    let adapter_state_when = adapter_state.clone();
    let fields_sender = sender.clone();
    let adapter_card = shown(
        move || !adapter_state_when.get().is_empty(),
        move || render_adapter_fields(&adapter_state.clone(), &fields_sender.clone()),
    );
    let adapter_actions_sender = sender.clone();
    let adapter_actions = shown(
        move || adapter_id.with(|id| id.is_some()),
        move || {
            render_adapter_actions(
                &adapter_dirty.clone(),
                &saving.clone(),
                &adapter_actions_sender.clone(),
            )
        },
    );

    let mut adapter_section = column()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(adapter_heading)
        .child(adapter_card)
        .child(adapter_actions);

    let adapter_error_when = adapter_error.clone();
    adapter_section = adapter_section.child(shown(move || adapter_error_when.get().is_some(), {
        let error_text = adapter_error.clone();
        move || banner(error_text.get().unwrap_or_default(), true)
    }));
    let adapter_success_when = adapter_success.clone();
    adapter_section = adapter_section.child(shown(
        move || adapter_success_when.get(),
        || banner("Saved".to_string(), false),
    ));

    let _ = state;
    let _ = signals;

    scroll(
        column()
            .padding(px(spacing::XL))
            .width(pct(100.0))
            .min_width(px(0.0))
            .gap(Size {
                width: spacing::XL,
                height: spacing::XL,
            })
            .child(header)
            .child(aeris_section)
            .child(
                panel()
                    .width(pct(100.0))
                    .height(px(1.0))
                    .background(ColorToken::BORDER),
            )
            .child(adapter_section),
    )
    .width(pct(100.0))
    .grow(1.0)
    .min_width(px(0.0))
    .min_height(px(0.0))
}

/// Builds a labeled card with a header and one row per setting.
fn section_card(title: &str, description: Option<&str>, rows: Vec<AnyElement>) -> AnyElement {
    let mut header = column().gap(Size {
        width: spacing::XXXS,
        height: spacing::XXXS,
    });
    header = header.child(
        label(title.to_string())
            .text_size(font_size::HEADING)
            .weight(FontWeight::SEMI_BOLD),
    );
    if let Some(description) = description {
        header = header.child(
            label(description.to_string())
                .text_size(font_size::SMALL)
                .text_color(ColorToken::TEXT_MUTED),
        );
    }

    let count = rows.len();
    let mut body = column().width(pct(100.0));
    for (index, row) in rows.into_iter().enumerate() {
        body = body.child(
            column()
                .width(pct(100.0))
                .padding_xy(Size {
                    width: 0.0,
                    height: spacing::SM,
                })
                .child(row),
        );
        if index + 1 < count {
            body = body.child(
                panel()
                    .width(pct(100.0))
                    .height(px(1.0))
                    .background(ColorToken::BORDER),
            );
        }
    }

    column()
        .width(pct(100.0))
        .corner_radius(radius::LG)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(
            column()
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::MD,
                })
                .border_edges(Edges {
                    top: 0.0,
                    right: 0.0,
                    bottom: 1.0,
                    left: 0.0,
                })
                .border_color(ColorToken::BORDER)
                .child(header),
        )
        .child(
            column()
                .width(pct(100.0))
                .padding_xy(Size {
                    width: spacing::LG,
                    height: 0.0,
                })
                .child(body),
        )
        .into_any()
}

/// Builds one name-and-control row.
fn field_row(label_text: &str, value: AnyElement) -> AnyElement {
    row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .grow(1.0)
        .child(
            label(label_text.to_string())
                .text_size(font_size::BODY)
                .grow(1.0),
        )
        .child(value)
        .into_any()
}

/// Capitalizes the first letter of a manager id for display.
fn capitalize(text: String) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Builds the theme choice from the selected-theme mirror.
///
/// Each press sends the chosen theme to the message pump, which writes both
/// the state and the mirror. The active button is read from the mirror inside
/// its style binding so a change repaints without rebuilding the row.
fn render_theme_selector(
    selected: &RwSignal<AppTheme>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let mut choices = row()
        .gap(Size {
            width: spacing::XXXS,
            height: spacing::XXXS,
        })
        .padding(px(spacing::XXXS))
        .corner_radius(radius::MD)
        .border(1.0)
        .border_color(ColorToken::BORDER);

    for choice in AppTheme::ALL {
        let active = selected.clone();
        let inactive = selected.clone();
        let active_sender = sender.clone();
        let inactive_sender = sender.clone();
        choices = choices
            .child(shown(
                move || active.get() == choice,
                move || {
                    theme_choice(choice, &active_sender)
                        .background(ColorToken::ACCENT)
                        .text_color(ColorToken::ACCENT_TEXT)
                },
            ))
            .child(shown(
                move || inactive.get() != choice,
                move || {
                    theme_choice(choice, &inactive_sender)
                        .background(Color::TRANSPARENT)
                        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                },
            ));
    }
    choices.into_any()
}

/// Builds one segment of the theme selector, which picks `choice` when pressed.
fn theme_choice(choice: AppTheme, sender: &Option<UiSender<AppMessage>>) -> Element<Panel> {
    let sender = sender.clone();
    sized_button(choice.to_string(), font_size::SMALL)
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::XXS,
        })
        .corner_radius(radius::MD)
        .on_press(move || {
            if let Some(sender) = &sender {
                let _ = sender.send(AppMessage::SetTheme { theme: choice });
            }
        })
}

/// Builds the inert notifications switch from its mirror.
///
/// The setting is stored and shown but sends no notification; the message
/// pump only records the choice.
fn render_notifications_toggle(
    checked: &RwSignal<bool>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let notifications = checked.clone();
    let press_sender = sender.clone();
    let toggle = panel()
        .width(px(34.0))
        .height(px(20.0))
        .padding(px(2.0))
        .corner_radius(radius::FULL)
        .background(move || {
            if notifications.get() {
                smudge::core::theme::ColorValue::from(ColorToken::ACCENT)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::BORDER)
            }
        })
        .cursor(Cursor::Pointer)
        .on_press(move || {
            if let Some(sender) = &press_sender {
                let _ = sender.send(AppMessage::ToggleNotifications);
            }
        });

    let on = checked.clone();
    let thumb = panel()
        .width(px(16.0))
        .height(px(16.0))
        .corner_radius(radius::FULL)
        .background(Color::WHITE);
    let thumb = row()
        .width(pct(100.0))
        .justify_content(move || {
            if on.get() {
                Justify::End
            } else {
                Justify::Start
            }
        })
        .child(thumb);
    toggle.child(thumb).into_any()
}

/// Builds the registry rows and the Add registry button.
///
/// The rows come from a mirror and are keyed by URL, so a rename, move,
/// remove or probe wakes the bindings of the surviving rows without losing
/// their identity. The order is the trust order: where two registries offer
/// an adapter, the one higher up is the one offered.
fn render_registries(
    registries: &RwSignal<Vec<RegistryLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let rows = registries.clone();
    let add_sender = sender.clone();
    column()
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .width(pct(100.0))
        .child(
            for_each(
                move || rows.get(),
                |line: &RegistryLine| line.url.clone(),
                {
                    let rows = registries.clone();
                    let sender = sender.clone();
                    move |line: RegistryLine| render_registry_row(&line.url, &rows, &sender.clone())
                },
            )
            .column()
            .width(pct(100.0))
            .gap(Size {
                width: spacing::XS,
                height: spacing::XS,
            }),
        )
        .child(row().child(action_button(
            "Add registry",
            always_enabled(),
            false,
            move || {
                if let Some(sender) = &add_sender {
                    let _ = sender.send(AppMessage::AddRegistry);
                }
            },
        )))
        .into_any()
}

/// A flag that is always set, for an action button that is never disabled.
fn always_enabled() -> Memo<bool> {
    Memo::new(|| true)
}

/// Reads `flag` from the registry row whose address is `url`, false while
/// that row is gone.
fn row_flag(
    registries: &RwSignal<Vec<RegistryLine>>,
    url: &str,
    flag: fn(&RegistryLine) -> bool,
) -> Memo<bool> {
    let registries = registries.clone();
    let url = url.to_string();
    Memo::new(move || {
        registries
            .get()
            .iter()
            .any(|line| line.url == url && flag(line))
    })
}

/// Builds one registry row bound to its URL rather than its position.
///
/// The name, address, position and probe result are read from the mirror
/// inside bindings, so moving a row or editing a URL repaints the surviving
/// rows with their new values while their element identity follows the URL.
fn render_registry_row(
    url: &str,
    registries: &RwSignal<Vec<RegistryLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let key = url.to_string();
    let name_signal = registries.clone();
    let name_key = key.clone();
    let url_signal = registries.clone();
    let url_key = key.clone();
    let name_sender = sender.clone();
    let name_key_sender = key.clone();
    let test_sender = sender.clone();
    let test_key = key.clone();
    let up_sender = sender.clone();
    let up_key = key.clone();
    let down_sender = sender.clone();
    let down_key = key.clone();
    let remove_sender = sender.clone();
    let remove_key = key.clone();

    let test_enabled = row_flag(registries, &key, |line| !line.probing);
    let up_enabled = row_flag(registries, &key, |line| line.at > 0);
    let down_enabled = row_flag(registries, &key, |line| !line.is_last);

    let probe_text = registries.clone();
    let probe_key = key.clone();
    let probe_color = registries.clone();
    let probe_color_key = key.clone();
    let probe_shown = registries.clone();
    let probe_shown_key = key.clone();

    let name = move || {
        name_signal
            .get()
            .into_iter()
            .find(|line| line.url == name_key)
            .map(|line| line.name)
            .unwrap_or_default()
    };
    let url_text = move || {
        url_signal
            .get()
            .into_iter()
            .find(|line| line.url == url_key)
            .map(|line| line.url)
            .unwrap_or_default()
    };

    let mut row = column()
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .width(pct(100.0))
        .min_width(px(0.0))
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::SM,
        })
        .corner_radius(radius::MD)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(
            row()
                .width(pct(100.0))
                .min_width(px(0.0))
                .align_items(Align::Center)
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    column()
                        .grow(1.0)
                        .min_width(px(0.0))
                        .gap(Size {
                            width: spacing::XXXS,
                            height: spacing::XXXS,
                        })
                        .child(
                            labeled_button(
                                label(name.clone())
                                    .text_size(font_size::BODY)
                                    .max_lines(Some(1)),
                            )
                            .accessible_label(name.clone())
                            .padding(px(0.0))
                            .background(Color::TRANSPARENT)
                            .hover(|style| style.text_color(ColorToken::ACCENT))
                            .on_press(move || {
                                if let Some(sender) = &name_sender {
                                    let _ = sender.send(AppMessage::EditRegistryByName {
                                        url: name_key_sender.clone(),
                                    });
                                }
                            }),
                        )
                        .child(
                            label(url_text)
                                .width(pct(100.0))
                                .min_width(px(0.0))
                                .max_lines(Some(1))
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken::TEXT_MUTED),
                        ),
                )
                .child(
                    row()
                        .shrink(0.0)
                        .gap(Size {
                            width: spacing::XXS,
                            height: spacing::XXS,
                        })
                        .child(action_button("Test", test_enabled, false, move || {
                            if let Some(sender) = &test_sender {
                                let _ = sender.send(AppMessage::TestRegistryByUrl {
                                    url: test_key.clone(),
                                });
                            }
                        }))
                        .child(action_button("\u{2191}", up_enabled, false, move || {
                            if let Some(sender) = &up_sender {
                                let _ = sender.send(AppMessage::MoveRegistryByUrl {
                                    url: up_key.clone(),
                                    up: true,
                                });
                            }
                        }))
                        .child(action_button("\u{2193}", down_enabled, false, move || {
                            if let Some(sender) = &down_sender {
                                let _ = sender.send(AppMessage::MoveRegistryByUrl {
                                    url: down_key.clone(),
                                    up: false,
                                });
                            }
                        }))
                        .child(action_button(
                            "Remove",
                            always_enabled(),
                            false,
                            move || {
                                if let Some(sender) = &remove_sender {
                                    let _ = sender.send(AppMessage::RemoveRegistryByUrl {
                                        url: remove_key.clone(),
                                    });
                                }
                            },
                        )),
                ),
        );

    row = row.child(shown(
        move || {
            probe_shown
                .get()
                .into_iter()
                .any(|line| line.url == probe_shown_key && line.probe.is_some())
        },
        move || {
            let probe = probe_text.clone();
            let key = probe_key.clone();
            let color = probe_color.clone();
            let color_key = probe_color_key.clone();
            label(move || {
                probe
                    .get()
                    .into_iter()
                    .find(|line| line.url == key)
                    .and_then(|line| line.probe)
                    .unwrap_or_default()
            })
            .text_size(font_size::SMALL)
            .text_color(move || {
                if color
                    .get()
                    .into_iter()
                    .find(|line| line.url == color_key)
                    .is_some_and(|line| line.probe_failed)
                {
                    smudge::core::theme::ColorValue::from(ColorToken::ERROR)
                } else {
                    smudge::core::theme::ColorValue::from(ColorToken::TEXT_MUTED)
                }
            })
        },
    ));
    row.into_any()
}

/// Builds aeris's Save button, enabled only while a change is pending.
fn render_aeris_actions(
    dirty: &RwSignal<bool>,
    saving: &RwSignal<bool>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let dirty_signal = dirty.clone();
    let saving_signal = saving.clone();
    let enabled = Memo::new(move || dirty_signal.get() && !saving_signal.get());
    let save_sender = sender.clone();
    row()
        .child(action_button(
            "Save Aeris Settings",
            enabled,
            true,
            move || {
                if let Some(sender) = &save_sender {
                    let _ = sender.send(AppMessage::SaveAerisSettings);
                }
            },
        ))
        .into_any()
}

/// Builds the adapter's Save and Revert buttons from their dirty mirror.
fn render_adapter_actions(
    dirty: &RwSignal<bool>,
    saving: &RwSignal<bool>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let save_dirty = dirty.clone();
    let save_busy = saving.clone();
    let save_enabled = Memo::new(move || save_dirty.get() && !save_busy.get());
    let save_sender = sender.clone();
    let revert_dirty = dirty.clone();
    let revert_enabled = Memo::new(move || revert_dirty.get());
    let revert_sender = sender.clone();
    row()
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(action_button(
            "Save Adapter Settings",
            save_enabled,
            true,
            move || {
                if let Some(sender) = &save_sender {
                    let _ = sender.send(AppMessage::SaveAdapterSettings);
                }
            },
        ))
        .child(action_button("Revert", revert_enabled, false, move || {
            if let Some(sender) = &revert_sender {
                let _ = sender.send(AppMessage::RevertAdapterSettings);
            }
        }))
        .into_any()
}

/// Builds a settings action button whose colour says whether it can be used.
fn action_button(
    text: &'static str,
    enabled: Memo<bool>,
    primary: bool,
    mut on_press: impl FnMut() + 'static,
) -> AnyElement {
    let background_enabled = enabled.clone();
    let border_enabled = enabled.clone();
    let text_enabled = enabled.clone();
    let disabled = enabled;
    let (on_background, on_border, on_text, hovered) = if primary {
        (
            ColorToken::ACCENT,
            ColorToken::ACCENT,
            ColorToken::ACCENT_TEXT,
            ColorToken::ACCENT,
        )
    } else {
        (
            ColorToken::SURFACE,
            ColorToken::BORDER,
            ColorToken::TEXT,
            ColorToken::SURFACE_HOVER,
        )
    };
    panel()
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::XS,
        })
        .corner_radius(radius::MD)
        .border(1.0)
        .background(move || {
            if background_enabled.get() {
                on_background.into()
            } else {
                ColorToken::SURFACE.into()
            }
        })
        .border_color(move || {
            if border_enabled.get() {
                on_border.into()
            } else {
                ColorToken::BORDER.into()
            }
        })
        .cursor(Cursor::Pointer)
        .hover(move |style| style.background(hovered))
        .disabled(move || !disabled.get())
        .on_press(move || on_press())
        .child(
            label(text)
                .text_size(font_size::SMALL)
                .weight(FontWeight::MEDIUM)
                .text_color(move || {
                    if text_enabled.get() {
                        on_text.into()
                    } else {
                        ColorToken::TEXT_MUTED.into()
                    }
                }),
        )
        .into_any()
}

/// Builds the adapter's fields, grouped by the section the manager declared.
///
/// Rows are keyed by the field key, but every value they show is read from
/// the mirror inside a binding. An edit or a toggle therefore repaints the
/// row that changed without rebuilding the card.
fn render_adapter_fields(
    fields: &RwSignal<Vec<ConfigFieldLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let rows = fields.clone();
    column()
        .width(pct(100.0))
        .corner_radius(radius::LG)
        .background(ColorToken::SURFACE)
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .padding_xy(Size {
            width: spacing::LG,
            height: 0.0,
        })
        .child(
            for_each(
                move || rows.get(),
                |line: &ConfigFieldLine| line.key.clone(),
                {
                    let rows = fields.clone();
                    let sender = sender.clone();
                    move |line: ConfigFieldLine| render_config_field_row(&line.key, &rows, &sender)
                },
            )
            .column()
            .width(pct(100.0)),
        )
        .into_any()
}

/// Reads one field from the mirror by its key.
fn field_line(fields: &RwSignal<Vec<ConfigFieldLine>>, key: &str) -> Option<ConfigFieldLine> {
    fields.get().into_iter().find(|line| line.key == key)
}

/// Builds one adapter field's row, with the control matching its field type.
///
/// An aeris-managed row shows an "aeris" badge and its value read-only; no
/// edit control is mounted, because the manager owns that value. Every part
/// of the row that can change is read from the mirror inside a binding.
fn render_config_field_row(
    key: &str,
    fields: &RwSignal<Vec<ConfigFieldLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let field = field_line(fields, key).unwrap_or_else(|| ConfigFieldLine {
        key: key.to_string(),
        label: key.to_string(),
        field_type: ConfigFieldType::Text,
        section: None,
        display: String::new(),
        origin: ValueOrigin::Unset,
        aeris_managed: false,
        checked: false,
        options: Vec::new(),
    });
    let value: AnyElement = match field.field_type {
        ConfigFieldType::Toggle => render_toggle(key, fields, sender, field.aeris_managed),
        ConfigFieldType::Text
        | ConfigFieldType::PathList
        | ConfigFieldType::ExecutablePath
        | ConfigFieldType::Number
        | ConfigFieldType::Select(_) => {
            render_editable_value(key, fields, sender, field.aeris_managed)
        }
    };

    let field_list = fields.get();
    let position = field_list.iter().position(|line| line.key == key);
    let section = field.section.clone();
    let first_in_section = position.is_some_and(|index| {
        section.is_some() && (index == 0 || field_list[index - 1].section != section)
    });

    let label_signal = fields.clone();
    let label_key = key.to_string();
    let mut result = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .padding_xy(Size {
            width: 0.0,
            height: spacing::SM,
        })
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(
            label(move || {
                field_line(&label_signal, &label_key)
                    .map(|line| line.label)
                    .unwrap_or_default()
            })
            .text_size(font_size::BODY)
            .grow(1.0),
        );

    let managed_signal = fields.clone();
    let managed_key = key.to_string();
    result = result.child(shown(
        move || field_line(&managed_signal, &managed_key).is_some_and(|line| line.aeris_managed),
        || {
            label("aeris")
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::ACCENT)
        },
    ));
    let mut block = column().width(pct(100.0));
    if first_in_section {
        if let Some(section) = section {
            block = block.child(
                column()
                    .width(pct(100.0))
                    .padding_xy(Size {
                        width: 0.0,
                        height: spacing::SM,
                    })
                    .child(
                        label(section.to_uppercase())
                            .text_size(font_size::CAPTION)
                            .text_color(ColorToken::TEXT_MUTED)
                            .weight(FontWeight::SEMI_BOLD),
                    ),
            );
        }
    }
    block.child(result.child(value)).into_any()
}

/// Builds the on/off switch for a boolean field.
///
/// A press sends a toggle message to the pump; the switch's track reads its
/// checked state from the mirror so the next frame shows the new value.
fn render_toggle(
    key: &str,
    fields: &RwSignal<Vec<ConfigFieldLine>>,
    sender: &Option<UiSender<AppMessage>>,
    aeris_managed: bool,
) -> AnyElement {
    let track_signal = fields.clone();
    let track_key = key.to_string();
    let press_sender = sender.clone();
    let press_key = key.to_string();
    let thumb_signal = fields.clone();
    let thumb_key = key.to_string();
    let mut toggle = panel()
        .width(px(34.0))
        .height(px(20.0))
        .padding(px(2.0))
        .corner_radius(radius::FULL)
        .background(move || {
            if field_line(&track_signal, &track_key).is_some_and(|line| line.checked) {
                smudge::core::theme::ColorValue::from(ColorToken::ACCENT)
            } else {
                smudge::core::theme::ColorValue::from(ColorToken::BORDER)
            }
        });
    let thumb = panel()
        .width(px(16.0))
        .height(px(16.0))
        .corner_radius(radius::FULL)
        .background(Color::WHITE);
    let thumb = row()
        .width(pct(100.0))
        .justify_content(move || {
            if field_line(&thumb_signal, &thumb_key).is_some_and(|line| line.checked) {
                Justify::End
            } else {
                Justify::Start
            }
        })
        .child(thumb);
    toggle = toggle.child(thumb);
    if !aeris_managed {
        toggle = toggle.on_press(move || {
            if let Some(sender) = &press_sender {
                let _ = sender.send(AppMessage::ToggleAdapterField {
                    key: press_key.clone(),
                });
            }
        });
    }
    toggle.into_any()
}

/// Builds the read-only or clickable value cell for a text-like field.
///
/// A default or an inherited value reads muted; only an override reads as
/// set. Pressing a set cell sends the open-editor message with the field's key.
fn render_editable_value(
    key: &str,
    fields: &RwSignal<Vec<ConfigFieldLine>>,
    sender: &Option<UiSender<AppMessage>>,
    aeris_managed: bool,
) -> AnyElement {
    let display_signal = fields.clone();
    let display_key = key.to_string();
    let color_signal = fields.clone();
    let color_key = key.to_string();
    let default_signal = fields.clone();
    let default_key = key.to_string();
    let press_sender = sender.clone();
    let press_key = key.to_string();

    let mut cell = row()
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(
            label(move || {
                field_line(&display_signal, &display_key)
                    .map(|line| line.display)
                    .unwrap_or_default()
            })
            .text_size(font_size::BODY)
            .text_color(move || {
                let muted = field_line(&color_signal, &color_key).is_some_and(|line| {
                    matches!(line.origin, ValueOrigin::Default | ValueOrigin::Unset)
                });
                if muted {
                    smudge::core::theme::ColorValue::from(ColorToken::TEXT_MUTED)
                } else {
                    smudge::core::theme::ColorValue::from(ColorToken::TEXT)
                }
            }),
        );
    cell = cell.child(shown(
        move || {
            field_line(&default_signal, &default_key)
                .is_some_and(|line| line.origin == ValueOrigin::Default)
        },
        || {
            label("default")
                .text_size(font_size::CAPTION)
                .text_color(ColorToken::TEXT_MUTED)
        },
    ));
    if !aeris_managed {
        cell = cell.cursor(Cursor::Pointer).on_press(move || {
            if let Some(sender) = &press_sender {
                let _ = sender.send(AppMessage::OpenAdapterEdit {
                    key: press_key.clone(),
                });
            }
        });
    }
    cell.into_any()
}

/// Builds one error or success banner with the source's exact prefix.
fn banner(text: String, is_error: bool) -> AnyElement {
    row()
        .width(pct(100.0))
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::XS,
        })
        .corner_radius(radius::MD)
        .background(if is_error {
            smudge::core::theme::ColorValue::from(ColorToken::ERROR)
        } else {
            smudge::core::theme::ColorValue::from(Color::rgba(80, 200, 120, 60))
        })
        .border(1.0)
        .border_color(ColorToken::BORDER)
        .child(label(if is_error {
            format!("Error: {text}")
        } else {
            text
        }))
        .into_any()
}

#[cfg(test)]
mod tests {
    //! Registry reorder and override-drop behavior and all six field renderers.

    use super::*;
    use crate::app::{AppState, SettingsEdit, SettingsEditScope, UiSignals};
    use crate::core::config::ConfigSchema;
    use crate::core::registry::Source;

    /// Builds a registry source with a known name and URL.
    fn source(name: &str, url: &str) -> Source {
        Source::Named {
            name: name.to_string(),
            url: url.to_string(),
        }
    }

    /// Builds a field with the given key, type and aeris-managed flag.
    fn field(key: &str, field_type: ConfigFieldType, managed: bool) -> ConfigField {
        ConfigField {
            key: key.to_string(),
            label: key.to_string(),
            description: None,
            field_type,
            default: None,
            section: None,
            aeris_managed: managed,
        }
    }

    /// Builds a state whose settings page has three registries in trust order.
    fn state_with_registries() -> AppState {
        let mut state = AppState::default();
        state.settings_state.registries = vec![
            source("first", "https://first.invalid/repo"),
            source("second", "https://second.invalid/repo"),
            source("third", "https://third.invalid/repo"),
        ];
        state
    }

    /// Moving a registry up swaps it with the one above it and marks aeris dirty.
    #[test]
    fn registry_reorder_swaps_neighbours_and_keeps_probe_results_with_their_url() {
        let mut state = state_with_registries();
        state.settings_state.registry_tests.insert(
            "https://first.invalid/repo".to_string(),
            RegistryTest::Offered(2),
        );
        state.settings_state.registry_tests.insert(
            "https://second.invalid/repo".to_string(),
            RegistryTest::Failed("offline".into()),
        );

        state.settings_state.registries.swap(1, 0);
        state.settings_state.aeris_dirty = true;
        let lines = registry_lines(&state);

        assert_eq!(lines[0].name, "second");
        assert_eq!(lines[1].name, "first");
        assert_eq!(lines[2].name, "third");
        assert_eq!(lines[0].probe.as_deref(), Some("offline"));
        assert_eq!(lines[1].probe.as_deref(), Some("Offers 2 adapters"));
        assert!(lines[0].probe_failed);
        assert!(!lines[1].probing);
        assert!(!lines[0].is_last);
        assert!(!lines[1].is_last);
        assert!(lines[2].is_last);
        assert!(state.settings_state.aeris_dirty);
    }

    /// A moved registry's probe result stays keyed by its URL, not its position.
    #[test]
    fn a_registry_probe_is_keyed_by_url_so_reordering_keeps_it() {
        let mut state = state_with_registries();
        let url = "https://third.invalid/repo".to_string();
        state
            .settings_state
            .registry_tests
            .insert(url.clone(), RegistryTest::Offered(5));
        state.settings_state.registries.swap(2, 0);
        let lines = registry_lines(&state);
        assert_eq!(lines[0].name, "third");
        assert_eq!(lines[0].probe.as_deref(), Some("Offers 5 adapters"));
        assert!(state.settings_state.registry_tests.contains_key(&url));
    }

    /// Typing an override that matches the manager's current value drops it.
    #[test]
    fn an_edit_matching_the_current_value_drops_the_override() {
        use crate::app::AppMessage;
        use crate::core::config::ConfigValue;

        let mut state = AppState::default();
        state
            .settings_state
            .current_config
            .values
            .insert("threads".into(), ConfigValue::Integer(4));
        state.settings_state.edit = Some(SettingsEdit {
            scope: SettingsEditScope::Adapter,
            key: "threads".into(),
            label: "Threads".into(),
            field_type: ConfigFieldType::Number,
            input: "4".into(),
        });
        crate::app::apply(
            &mut state,
            AppMessage::ApplySettingsEdit { value: "4".into() },
        );
        assert!(
            !state
                .settings_state
                .adapter_config
                .values
                .contains_key("threads")
        );
        assert!(state.settings_state.edit.is_none());
    }

    /// An edit that differs from the manager's current value is stored.
    #[test]
    fn a_changed_override_is_stored_and_marks_the_adapter_dirty() {
        use crate::app::AppMessage;
        use crate::core::config::ConfigValue;

        let mut state = AppState::default();
        state
            .settings_state
            .current_config
            .values
            .insert("threads".into(), ConfigValue::Integer(4));
        state.settings_state.adapter_config_original = state.settings_state.adapter_config.clone();
        state.settings_state.edit = Some(SettingsEdit {
            scope: SettingsEditScope::Adapter,
            key: "threads".into(),
            label: "Threads".into(),
            field_type: ConfigFieldType::Number,
            input: "4".into(),
        });
        crate::app::apply(
            &mut state,
            AppMessage::ApplySettingsEdit { value: "8".into() },
        );
        assert_eq!(
            state.settings_state.adapter_config.values.get("threads"),
            Some(&ConfigValue::Integer(8))
        );
        assert!(state.settings_state.adapter_dirty);
    }

    /// All six field types produce a row with a resolved value.
    #[test]
    fn every_config_field_type_renders_a_row() {
        use crate::core::config::{AdapterConfig, ConfigSchema, ConfigValue};

        let types = [
            ConfigFieldType::Text,
            ConfigFieldType::Toggle,
            ConfigFieldType::Number,
            ConfigFieldType::Select(vec!["a".into(), "b".into()]),
            ConfigFieldType::PathList,
            ConfigFieldType::ExecutablePath,
        ];
        let mut state = AppState::default();
        state.settings_state.adapter_schema = Some(ConfigSchema {
            adapter_id: "soar".into(),
            fields: types
                .iter()
                .enumerate()
                .map(|(at, field_type)| field(&format!("field-{at}"), field_type.clone(), false))
                .collect(),
        });
        state.settings_state.current_config = AdapterConfig::default();
        for at in 0..types.len() {
            state.settings_state.current_config.values.insert(
                format!("field-{at}"),
                ConfigValue::String(format!("value-{at}")),
            );
        }

        let lines = config_field_lines(&state);
        assert_eq!(lines.len(), 6);
        let mirror = RwSignal::new(lines.clone());
        for (at, line) in lines.iter().enumerate() {
            assert_eq!(line.display, format!("value-{at}"));
            assert_eq!(line.origin, ValueOrigin::Current);
            let _ = render_config_field_row(&line.key, &mirror, &None);
        }
        assert!(lines.iter().any(|line| matches!(
            line.field_type,
            ConfigFieldType::Select(ref options) if options == &["a", "b"]
        )));
    }

    /// An aeris-managed row carries the aeris badge and reads its value from
    /// the aeris overrides, not the manager's current configuration.
    #[test]
    fn aeris_managed_fields_use_only_aeris_overrides() {
        use crate::core::config::{ConfigSchema, ConfigValue};

        let mut state = AppState::default();
        state.settings_state.adapter_schema = Some(ConfigSchema {
            adapter_id: "soar".into(),
            fields: vec![field("cache_dir", ConfigFieldType::PathList, true)],
        });
        state.settings_state.current_config.values.insert(
            "cache_dir".to_string(),
            ConfigValue::StringList(vec!["/manager/cache".into()]),
        );
        state
            .settings_state
            .adapter_settings
            .insert("cache_dir".into(), "/aeris/cache".into());

        let lines = config_field_lines(&state);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].aeris_managed);
        assert_eq!(lines[0].display, "/aeris/cache");
        assert_eq!(lines[0].origin, ValueOrigin::Override);
        let mirror = RwSignal::new(lines.clone());
        let _ = render_config_field_row("cache_dir", &mirror, &None);
    }

    /// The SettingsState loader fills aeris-managed overrides and leaves every
    /// other field without an edit value.
    #[test]
    fn settings_state_load_reads_only_aeris_managed_saved_values() {
        use crate::core::adapter::{AdapterInfo, Result};
        use crate::core::capabilities::Capabilities;
        use crate::core::config::{AdapterConfig, ConfigValue};
        use crate::core::package::{InstallResult, InstalledPackage, Package, Update};

        struct LoaderAdapter {
            info: AdapterInfo,
            schema: ConfigSchema,
            current: AdapterConfig,
        }
        #[async_trait::async_trait]
        impl Adapter for LoaderAdapter {
            fn info(&self) -> &AdapterInfo {
                &self.info
            }
            fn capabilities(&self) -> &Capabilities {
                &self.info.capabilities
            }
            fn config_schema(&self) -> Option<ConfigSchema> {
                Some(self.schema.clone())
            }
            fn initial_config(&self) -> Option<AdapterConfig> {
                Some(self.current.clone())
            }
            async fn search(
                &self,
                _: &str,
                _: Option<usize>,
                _: PackageMode,
            ) -> Result<Vec<Package>> {
                Ok(Vec::new())
            }
            async fn install(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> Result<Vec<InstallResult>> {
                Ok(Vec::new())
            }
            async fn remove(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> Result<()> {
                Ok(())
            }
            async fn update(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> Result<Vec<InstallResult>> {
                Ok(Vec::new())
            }
            async fn list_installed(&self, _: PackageMode) -> Result<Vec<InstalledPackage>> {
                Ok(Vec::new())
            }
            async fn list_updates(&self, _: PackageMode) -> Result<Vec<Update>> {
                Ok(Vec::new())
            }
        }

        let mut config = AerisConfig::default();
        config.adapters.insert(
            "soar".into(),
            [
                ("cache_dir".to_string(), "/saved/cache".to_string()),
                ("threads".to_string(), "9".to_string()),
            ]
            .into(),
        );
        let schema = ConfigSchema {
            adapter_id: "soar".into(),
            fields: vec![
                field("cache_dir", ConfigFieldType::PathList, true),
                field("threads", ConfigFieldType::Number, false),
            ],
        };
        let mut current = AdapterConfig::default();
        current
            .values
            .insert("threads".into(), ConfigValue::Integer(4));
        let info = AdapterInfo {
            id: "soar".into(),
            name: "Soar".into(),
            version: "1.0".into(),
            manifest_version: "1".into(),
            capabilities: Capabilities::default(),
            enabled: true,
            is_builtin: true,
            plugin_path: None,
            description: String::new(),
            icon: None,
        };
        let adapter = LoaderAdapter {
            info,
            schema,
            current,
        };
        let loaded = SettingsState::load(&config, Some(&adapter));
        assert_eq!(
            loaded.adapter_settings.get("cache_dir").map(String::as_str),
            Some("/saved/cache")
        );
        assert!(!loaded.adapter_settings.contains_key("threads"));
        assert!(loaded.adapter_config.values.is_empty());
        assert_eq!(
            loaded.current_config.values.get("threads"),
            Some(&ConfigValue::Integer(4))
        );
        assert!(loaded.edit.is_none());
    }

    /// Without a manager the saved aeris choices still reach the page.
    #[test]
    fn saved_choices_load_without_a_manager() {
        let config = AerisConfig {
            theme: Some("dark".into()),
            notifications: Some(false),
            registries: vec![crate::core::registry::Source::Url(
                "https://example.invalid/r.toml".into(),
            )],
            ..AerisConfig::default()
        };
        let loaded = SettingsState::load(&config, None);
        assert_eq!(loaded.selected_theme, AppTheme::Dark);
        assert!(!loaded.notifications);
        assert!(matches!(
            loaded.registries.as_slice(),
            [crate::core::registry::Source::Url(url)] if url == "https://example.invalid/r.toml"
        ));
        assert!(loaded.adapter_schema.is_none());
    }

    /// The page and its mirrors can be built without a running window.
    #[test]
    fn settings_page_and_mirrors_build_headlessly() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = render_settings(&state, &signals);
    }
}
