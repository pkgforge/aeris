//! The dashboard page: the counts a person sees first and the actions most
//! often taken next.
//!
//! The page reads the state it is given and the mirrors the shell keeps. It
//! never calls a manager: every button sends an [`AppMessage`] through the
//! sender carried in the state, and the message pump applies it. The mirrors
//! are read inside bindings so a value that changes after the element tree is
//! built repaints only the label that shows it.

use std::sync::Arc;

use smudge::core::channel::UiSender;
use smudge::core::element::AnyElement;
use smudge::core::style::{Edges, px};
use smudge::prelude::*;

use crate::app::{AppMessage, AppState, UiSignals, View};
use crate::components::button::{labeled_button, outlined_button};
use crate::core::privilege::PackageMode;
use crate::styles::{font_size, radius, spacing};
use crate::theme::current_theme;

/// The six numbers the dashboard summarizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DashboardStats {
    /// How many packages are installed in the current scope.
    pub installed_count: usize,
    /// How many updates the managers reported.
    pub update_count: usize,
    /// Whether an update check has completed at least once.
    pub updates_checked: bool,
    /// The scope the dashboard is counting.
    pub current_mode: PackageMode,
    /// How many installed packages reported a problem.
    pub unhealthy_count: usize,
    /// How many managers are enabled.
    pub adapter_count: usize,
}

/// Computes the dashboard's six values from the application's state.
///
/// The installed and update counts come from the most recent results, the
/// health count from the packages that reported a problem, and the adapter
/// count from the managers that are still enabled. A manager turned off does
/// not contribute to the count it would otherwise have.
pub fn dashboard_stats(state: &AppState) -> DashboardStats {
    DashboardStats {
        installed_count: state.installed_state.packages.len(),
        update_count: state.updates_state.updates.len(),
        updates_checked: state.updates_state.checked,
        current_mode: state.current_mode,
        unhealthy_count: state
            .installed_state
            .packages
            .iter()
            .filter(|package| !package.is_healthy)
            .count(),
        adapter_count: state.adapter_manager.enabled_adapters().len(),
    }
}

/// Builds the dashboard page from the state and its signal mirrors.
///
/// The three cards navigate to their pages. The quick actions repeat the
/// source's Search, Refresh, Check Updates and Sync Repos actions, each
/// carried as a message rather than started here. The health warning appears
/// only while at least one installed package is unhealthy and offers a button
/// that opens the Installed page.
pub fn render_dashboard(state: &AppState, signals: &UiSignals) -> impl IntoElement {
    let sender = state.ui_sender.clone();

    let first_load_sender = sender.clone();
    smudge::core::reactive::RenderEffect::new(move || {
        if let Some(sender) = &first_load_sender {
            let _ = sender.send(AppMessage::DashboardAutoLoad);
        }
    });

    let installed = signals.installed_packages.clone();
    let updates = signals.updates.clone();
    let view_mode = signals.current_mode.clone();
    let label_mode = signals.current_mode.clone();
    let checked = signals.updates_checked.clone();
    let adapter_count = signals.adapter_count.clone();

    let installed_card = stat_card(
        move || match label_mode.get() {
            PackageMode::User => "Installed (User)".to_string(),
            PackageMode::System => "Installed (System)".to_string(),
        },
        move || installed.get().len().to_string(),
        "stat-installed",
        View::Installed,
        sender.clone(),
    );
    let updates_card = stat_card(
        || "Updates".to_string(),
        move || {
            let updates = updates.get();
            if !checked.get() {
                "?".to_string()
            } else if updates.is_empty() {
                "Up to date".to_string()
            } else {
                updates.len().to_string()
            }
        },
        "stat-updates",
        View::Updates,
        sender.clone(),
    );
    let adapters_card = stat_card(
        || "Adapters".to_string(),
        move || adapter_count.get().to_string(),
        "stat-adapters",
        View::AdapterInfo,
        sender.clone(),
    );
    let content = column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::XXL,
            height: spacing::XXL,
        })
        .child(
            column()
                .gap(Size {
                    width: spacing::XXS,
                    height: spacing::XXS,
                })
                .child(
                    label("Dashboard")
                        .text_size(font_size::TITLE)
                        .weight(FontWeight::SEMI_BOLD),
                )
                .child(
                    label(move || {
                        let mode = match view_mode.get() {
                            PackageMode::User => "User",
                            PackageMode::System => "System",
                        };
                        format!("Managing {mode} packages.")
                    })
                    .text_size(font_size::SMALL)
                    .text_color(ColorToken::TEXT_MUTED),
                ),
        )
        .child(
            row()
                .width(pct(100.0))
                .gap(Size {
                    width: spacing::MD,
                    height: spacing::MD,
                })
                .child(installed_card)
                .child(updates_card)
                .child(adapters_card),
        )
        .child(
            column()
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    label("Quick Actions")
                        .text_size(font_size::HEADING)
                        .weight(FontWeight::SEMI_BOLD),
                )
                .child(
                    row()
                        .gap(Size {
                            width: spacing::SM,
                            height: spacing::SM,
                        })
                        .child(action_button(
                            "Search",
                            || AppMessage::SetView { view: View::Browse },
                            sender.clone(),
                            true,
                        ))
                        .child(action_button(
                            "Refresh",
                            || AppMessage::RefreshInstalled,
                            sender.clone(),
                            false,
                        ))
                        .child(action_button(
                            "Check Updates",
                            || AppMessage::CheckUpdates,
                            sender.clone(),
                            false,
                        ))
                        .child(action_button(
                            "Sync Repos",
                            || AppMessage::SyncRepos,
                            sender.clone(),
                            false,
                        )),
                ),
        );

    let healthy = signals.installed_packages.clone();
    let background_theme = signals.selected_theme.clone();
    let border_theme = signals.selected_theme.clone();
    let health_sender = sender.clone();
    let health = row()
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::SM,
        })
        .width(pct(100.0))
        .background(move || {
            let (background, _) = danger_tints(current_theme(background_theme.get()).danger);
            smudge::core::theme::ColorValue::from(background)
        })
        .border(1.0)
        .border_color(move || {
            let (_, border) = danger_tints(current_theme(border_theme.get()).danger);
            smudge::core::theme::ColorValue::from(border)
        })
        .corner_radius(radius::MD)
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .child(
            label(move || {
                let count = healthy
                    .get()
                    .iter()
                    .filter(|package| package.status == "Unhealthy")
                    .count();
                format!("\u{26a0} {count} package(s) with issues")
            })
            .text_size(font_size::SMALL)
            .text_color(ColorToken::ERROR),
        )
        .child(
            outlined_button("View")
                .padding_xy(Size {
                    width: spacing::MD,
                    height: spacing::XXS,
                })
                .corner_radius(radius::MD)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .background(ColorToken::SURFACE)
                .on_press(move || {
                    if let Some(sender) = &health_sender {
                        let _ = sender.send(AppMessage::SetView {
                            view: View::Installed,
                        });
                    }
                }),
        );
    let health_flag = signals.installed_packages.clone();
    let health = health.hidden(move || {
        !health_flag
            .get()
            .iter()
            .any(|package| package.status == "Unhealthy")
    });

    scroll(
        column()
            .padding(px(spacing::XL))
            .width(pct(100.0))
            .min_width(px(0.0))
            .child(content.child(health)),
    )
    .width(pct(100.0))
    .grow(1.0)
    .min_width(px(0.0))
    .min_height(px(0.0))
}

/// Builds one clickable summary card with the value drawn inside it.
///
/// The card fills the space its row has left and sends the named destination
/// when pressed, matching the source's stat-card navigation.
fn stat_card(
    caption: impl Fn() -> String + 'static,
    value: impl Fn() -> String + 'static,
    id: &'static str,
    view: View,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    column()
        .padding(px(spacing::LG))
        .background(ColorToken::SURFACE)
        .border_edges(Edges {
            top: 1.0,
            right: 1.0,
            bottom: 1.0,
            left: 4.0,
        })
        .border_color(ColorToken::BORDER)
        .corner_radius(radius::LG)
        .cursor(Cursor::Pointer)
        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
        .on_press(move || {
            if let Some(sender) = &sender {
                let _ = sender.send(AppMessage::SetView { view });
            }
        })
        .grow(1.0)
        .basis(px(0.0))
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .accessible_label(id)
        .child(
            label(value)
                .text_size(font_size::DISPLAY)
                .weight(FontWeight::BOLD),
        )
        .child(label(caption).text_size(font_size::SMALL))
        .into_any()
}

/// Builds one quick-action button that sends the message built by `make`
/// when pressed.
///
/// The primary action uses the accent palette; the other three stay outlined.
fn action_button(
    text: &'static str,
    make: fn() -> AppMessage,
    sender: Option<UiSender<AppMessage>>,
    primary: bool,
) -> AnyElement {
    let button = labeled_button(
        label(text)
            .text_size(font_size::SMALL)
            .weight(FontWeight::MEDIUM),
    )
    .accessible_label(text)
    .padding_xy(Size {
        width: spacing::LG,
        height: spacing::SM,
    })
    .corner_radius(radius::MD)
    .border(1.0);
    let button = if primary {
        button.primary().border_color(ColorToken::ACCENT)
    } else {
        button
            .background(ColorToken::SURFACE)
            .border_color(ColorToken::BORDER)
            .hover(|style| style.background(ColorToken::SURFACE_HOVER))
    };
    let make = Arc::new(make);
    button
        .on_press(move || {
            if let Some(sender) = &sender {
                let _ = sender.send(make());
            }
        })
        .into_any()
}

/// Returns the health banner's fill and border from the danger palette.
///
/// The source paints the fill at twelve percent and the border at thirty
/// percent of the danger color, both over the window background.
fn danger_tints(color: [f32; 4]) -> (Color, Color) {
    (tinted(color, 0.12), tinted(color, 0.3))
}

/// Converts one normalized HSL entry and an alpha fraction into a color.
fn tinted(color: [f32; 4], alpha: f32) -> Color {
    let [h, s, l, _] = color;
    let hue = h * 360.0;
    let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let second = chroma * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let light = l - chroma / 2.0;
    let (r, g, b) = if hue < 60.0 {
        (chroma, second, 0.0)
    } else if hue < 180.0 {
        (0.0, chroma, second)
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

#[cfg(test)]
mod tests {
    //! The six-field count test and the danger tints.

    use super::{DashboardStats, danger_tints, dashboard_stats};
    use crate::app::{AppState, UiSignals};
    use crate::core::package::{InstalledPackage, Package, Update};
    use crate::core::privilege::PackageMode;
    use crate::theme::current_theme;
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
            installed: true,
            update_available: false,
            category: None,
            tags: Vec::new(),
            icon_url: None,
        }
    }

    /// Builds an installed package with the requested health.
    fn installed(name: &str, healthy: bool) -> InstalledPackage {
        InstalledPackage {
            package: package(name),
            installed_at: "today".into(),
            install_size: 10,
            install_path: None,
            pinned: false,
            auto_installed: false,
            is_healthy: healthy,
            profile: None,
        }
    }

    /// Builds an update for a named package.
    fn update(name: &str) -> Update {
        Update {
            package: package(name),
            current_version: "1.0".into(),
            new_version: "2.0".into(),
            download_size: None,
            is_security: false,
            changelog_url: None,
        }
    }

    /// Every field of `DashboardStats` is present and reads its own count.
    #[test]
    fn dashboard_stats_constructs_all_six_fields_and_matches_the_mirrors() {
        let constructed = DashboardStats {
            installed_count: 3,
            update_count: 2,
            updates_checked: true,
            current_mode: PackageMode::System,
            unhealthy_count: 1,
            adapter_count: 4,
        };
        assert_eq!(constructed.installed_count, 3);
        assert_eq!(constructed.update_count, 2);
        assert!(constructed.updates_checked);
        assert_eq!(constructed.current_mode, PackageMode::System);
        assert_eq!(constructed.unhealthy_count, 1);
        assert_eq!(constructed.adapter_count, 4);

        let mut state = AppState::default();
        state.installed_state.packages = vec![
            installed("healthy", true),
            installed("broken", false),
            installed("also-healthy", true),
        ];
        state.updates_state.updates = vec![update("one"), update("two")];
        state.updates_state.checked = true;
        state.current_mode = PackageMode::System;

        let signals = UiSignals::from_state(&state);
        signals.sync(&state);
        let computed = dashboard_stats(&state);

        assert_eq!(
            computed.installed_count,
            signals.installed_packages.get().len()
        );
        assert_eq!(computed.update_count, signals.updates.get().len());
        assert_eq!(computed.current_mode, signals.current_mode.get());
        assert!(computed.updates_checked);
        assert_eq!(computed.unhealthy_count, 1);
        assert_eq!(
            computed.adapter_count,
            state.adapter_manager.enabled_adapters().len()
        );
    }

    /// The health banner uses the twelve and thirty percent danger tints.
    #[test]
    fn danger_tints_use_the_source_alphas() {
        let (background, border) = danger_tints(current_theme(crate::app::AppTheme::Light).danger);
        assert_eq!(background.a, 31);
        assert_eq!(border.a, 77);
    }
}
