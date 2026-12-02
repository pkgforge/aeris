//! The declarative manifest page and the data model it renders.
//!
//! The manifest describes which packages should be present. A diff compares
//! that declaration with what is installed, and an apply report records what
//! happened when the diff was enacted. The edit types hold the form state used
//! to add or change one declaration. Every value that can change after the
//! tree is built is read from a mirror in [`crate::app::UiSignals`] inside a
//! binding; no button here touches a manager or the manifest file directly.

use std::collections::HashMap;
use std::path::PathBuf;

use smudge::core::channel::UiSender;
use smudge::core::element::{AnyElement, for_each};
use smudge::core::reactive::RwSignal;
use smudge::core::style::Edges;
use smudge::prelude::*;
use smudge::widgets::checkbox;

use crate::app::{AppMessage, AppState, UiSignals};
use crate::components::button::{
    dialog_button, labeled_button, primary_dialog_button, sized_button,
};
use crate::components::shown::shown;
use crate::styles::{font_size, radius, spacing};

/// One package's declared version alongside the version installed locally.
#[derive(Debug, Clone, Default)]
pub struct ManifestEntry {
    /// The package name as written in the manifest.
    pub name: String,
    /// The currently installed version, when the package is installed.
    pub current_version: Option<String>,
    /// The version the manifest asks for, when it differs from the current one.
    pub new_version: Option<String>,
}

/// The reconciliation between a manifest declaration and the installed set.
#[derive(Debug, Clone, Default)]
pub struct ManifestDiff {
    /// Declared packages that are not installed yet.
    pub to_install: Vec<ManifestEntry>,
    /// Installed packages whose version differs from the declaration.
    pub to_update: Vec<ManifestEntry>,
    /// Installed packages that are not declared in the manifest.
    pub to_remove: Vec<ManifestEntry>,
    /// Declared packages already present at the declared version.
    pub in_sync: Vec<String>,
    /// Declared packages no enabled repository could resolve.
    pub not_found: Vec<String>,
    /// Map of package name to the name of the missing profile it references.
    pub invalid_profiles: HashMap<String, String>,
}

/// Counts from one attempt to apply a manifest diff.
#[derive(Debug, Clone, PartialEq, Copy, Default)]
pub struct ManifestApplyReport {
    /// How many packages were installed successfully.
    pub installed: usize,
    /// How many packages were updated successfully.
    pub updated: usize,
    /// How many packages were removed successfully.
    pub removed: usize,
    /// How many operations failed.
    pub failed: usize,
}

/// Flat snapshot of an editable manifest entry.
///
/// Strings use "" for unset to keep the modal form bindings simple. The
/// adapter decides Simple vs Detailed when serializing back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManifestEntrySnapshot {
    /// The package name.
    pub name: String,
    /// The declared version, or an empty string for any version.
    pub version: String,
    /// The optional repository to resolve the package from.
    pub repo: String,
    /// A direct download URL.
    pub url: String,
    /// An `owner/repo` GitHub source.
    pub github: String,
    /// An `owner/repo` GitLab source.
    pub gitlab: String,
    /// A pattern selecting a release asset.
    pub asset_pattern: String,
    /// A pattern selecting a release tag.
    pub tag_pattern: String,
    /// Whether prerelease assets may be chosen.
    pub include_prerelease: bool,
    /// Build commands, separated by semicolons on disk.
    pub build_commands: String,
    /// Build dependencies, separated by commas on disk.
    pub build_dependencies: String,
    /// Patterns selecting files from a downloaded archive.
    pub install_patterns: String,
    /// The profile the package belongs to.
    pub profile: String,
    /// Whether the installed package must not be updated away.
    pub pinned: bool,
    /// Whether only the package binary is kept.
    pub binary_only: bool,
}

impl ManifestEntrySnapshot {
    /// Whether this entry has any field set beyond a bare version.
    ///
    /// Used to decide whether to write Simple or Detailed form.
    pub fn needs_detailed(&self) -> bool {
        !self.repo.is_empty()
            || !self.url.is_empty()
            || !self.github.is_empty()
            || !self.gitlab.is_empty()
            || !self.asset_pattern.is_empty()
            || !self.tag_pattern.is_empty()
            || self.include_prerelease
            || !self.build_commands.is_empty()
            || !self.build_dependencies.is_empty()
            || !self.install_patterns.is_empty()
            || !self.profile.is_empty()
            || self.pinned
            || self.binary_only
    }
}

/// Where a manifest load stands, including any error text.
#[derive(Debug)]
pub enum ManifestStatus {
    /// No load has been attempted yet.
    Idle,
    /// A load is in progress.
    Loading,
    /// No manifest file exists at the resolved path.
    FileMissing,
    /// The manifest file could not be parsed.
    ParseError(String),
    /// A diff was computed successfully.
    Loaded(ManifestDiff),
    /// The load failed for another reason.
    Failed(String),
}

impl Default for ManifestStatus {
    fn default() -> Self {
        Self::Idle
    }
}

/// Whether the edit form adds a new entry or changes an existing one.
#[derive(Debug, Clone, PartialEq)]
pub enum ManifestEditKind {
    /// A new package declaration.
    Add,
    /// An edit of the named package declaration.
    Edit(String),
}

/// Form state for the manifest entry editor.
///
/// The twelve input fields are plain strings bound to signals by the editor
/// rendering; the three remaining fields are plain boolean flags.
#[derive(Clone, PartialEq)]
pub struct ManifestEditModal {
    /// Whether the form adds or edits an entry.
    pub kind: ManifestEditKind,
    /// The package name input.
    pub name_input: String,
    /// The declared version input.
    pub version_input: String,
    /// The optional repository input.
    pub repo_input: String,
    /// The direct download URL input.
    pub url_input: String,
    /// The GitHub source input.
    pub github_input: String,
    /// The GitLab source input.
    pub gitlab_input: String,
    /// The release asset pattern input.
    pub asset_pattern_input: String,
    /// The release tag pattern input.
    pub tag_pattern_input: String,
    /// The build commands input.
    pub build_commands_input: String,
    /// The build dependencies input.
    pub build_dependencies_input: String,
    /// The install patterns input.
    pub install_patterns_input: String,
    /// The profile name input.
    pub profile_input: String,
    /// Whether prerelease assets may be chosen.
    pub include_prerelease: bool,
    /// Whether the installed package must not be updated away.
    pub pinned: bool,
    /// Whether only the package binary is kept.
    pub binary_only: bool,
}

/// Everything the manifest view needs to render and act on the manifest.
#[derive(Default)]
pub struct ManifestState {
    /// Where the manifest file lives, when known.
    pub path: Option<PathBuf>,
    /// The current load state.
    pub status: ManifestStatus,
    /// Whether applying the diff also removes undeclared packages.
    pub prune: bool,
    /// Whether an apply is in progress.
    pub applying: bool,
    /// The report from the most recent apply.
    pub last_report: Option<ManifestApplyReport>,
    /// The error text from a failed apply.
    pub apply_error: Option<String>,
    /// The error text from a failed save.
    pub save_error: Option<String>,
    /// The open entry editor, if any.
    pub edit: Option<ManifestEditModal>,
    /// Whether the editor should take focus when it is mounted.
    pub pending_edit_focus: bool,
    /// The name of the selected entry.
    pub selected_entry: Option<String>,
    /// The snapshot shown in the detail panel.
    pub selected_snapshot: Option<ManifestEntrySnapshot>,
}

#[cfg(test)]
/// Tests for the manifest data model.
mod tests {
    use super::{ManifestEditKind, ManifestEditModal, ManifestEntrySnapshot, ManifestStatus};

    /// A snapshot with every field empty.
    fn blank_snapshot() -> ManifestEntrySnapshot {
        ManifestEntrySnapshot {
            name: String::new(),
            version: String::new(),
            repo: String::new(),
            url: String::new(),
            github: String::new(),
            gitlab: String::new(),
            asset_pattern: String::new(),
            tag_pattern: String::new(),
            include_prerelease: false,
            build_commands: String::new(),
            build_dependencies: String::new(),
            install_patterns: String::new(),
            profile: String::new(),
            pinned: false,
            binary_only: false,
        }
    }

    /// Checks that setting one field makes a detailed form necessary.
    fn assert_only_field_detailed(name: &str, set: impl FnOnce(&mut ManifestEntrySnapshot)) {
        let mut snapshot = blank_snapshot();
        assert!(!snapshot.needs_detailed(), "{name}: empty snapshot");
        set(&mut snapshot);
        assert!(
            snapshot.needs_detailed(),
            "{name}: setting the field alone must require detailed form"
        );
    }

    /// Each string and bool field independently requires a detailed form.
    #[test]
    fn needs_detailed_is_true_for_each_string_and_bool_condition() {
        assert_only_field_detailed("repo", |s| s.repo.push('x'));
        assert_only_field_detailed("url", |s| s.url.push('x'));
        assert_only_field_detailed("github", |s| s.github.push('x'));
        assert_only_field_detailed("gitlab", |s| s.gitlab.push('x'));
        assert_only_field_detailed("asset_pattern", |s| s.asset_pattern.push('x'));
        assert_only_field_detailed("tag_pattern", |s| s.tag_pattern.push('x'));
        assert_only_field_detailed("build_commands", |s| s.build_commands.push('x'));
        assert_only_field_detailed("build_dependencies", |s| s.build_dependencies.push('x'));
        assert_only_field_detailed("install_patterns", |s| s.install_patterns.push('x'));
        assert_only_field_detailed("profile", |s| s.profile.push('x'));
        assert_only_field_detailed("include_prerelease", |s| s.include_prerelease = true);
        assert_only_field_detailed("pinned", |s| s.pinned = true);
        assert_only_field_detailed("binary_only", |s| s.binary_only = true);

        let mut bare_version = blank_snapshot();
        bare_version.name.push_str("fd");
        bare_version.version.push_str("*");
        assert!(!bare_version.needs_detailed());
    }

    /// The editor exposes twelve text inputs and three boolean switches.
    #[test]
    fn the_edit_modal_has_the_twelve_inputs_and_three_bools() {
        let modal = ManifestEditModal {
            kind: ManifestEditKind::Add,
            name_input: "name_input".to_string(),
            version_input: "version_input".to_string(),
            repo_input: "repo_input".to_string(),
            url_input: "url_input".to_string(),
            github_input: "github_input".to_string(),
            gitlab_input: "gitlab_input".to_string(),
            asset_pattern_input: "asset_pattern_input".to_string(),
            tag_pattern_input: "tag_pattern_input".to_string(),
            build_commands_input: "build_commands_input".to_string(),
            build_dependencies_input: "build_dependencies_input".to_string(),
            install_patterns_input: "install_patterns_input".to_string(),
            profile_input: "profile_input".to_string(),
            include_prerelease: true,
            pinned: true,
            binary_only: true,
        };

        assert_eq!(modal.name_input, "name_input");
        assert_eq!(modal.version_input, "version_input");
        assert_eq!(modal.repo_input, "repo_input");
        assert_eq!(modal.url_input, "url_input");
        assert_eq!(modal.github_input, "github_input");
        assert_eq!(modal.gitlab_input, "gitlab_input");
        assert_eq!(modal.asset_pattern_input, "asset_pattern_input");
        assert_eq!(modal.tag_pattern_input, "tag_pattern_input");
        assert_eq!(modal.build_commands_input, "build_commands_input");
        assert_eq!(modal.build_dependencies_input, "build_dependencies_input");
        assert_eq!(modal.install_patterns_input, "install_patterns_input");
        assert_eq!(modal.profile_input, "profile_input");
        assert!(modal.include_prerelease);
        assert!(modal.pinned);
        assert!(modal.binary_only);
    }

    /// A new manifest state starts idle with no editor open.
    #[test]
    fn a_fresh_manifest_state_is_idle_with_no_editor() {
        let state = super::ManifestState::default();
        assert!(matches!(state.status, ManifestStatus::Idle));
        assert!(state.edit.is_none());
    }
}

/// One row of a manifest diff, in a cloneable form for reactive cards.
#[derive(Debug, Clone, PartialEq)]
pub struct ManifestEntryLine {
    /// The package name as declared or installed.
    pub name: String,
    /// The installed version, when one is present.
    pub current_version: Option<String>,
    /// The version the manifest asks for, when it differs.
    pub new_version: Option<String>,
    /// The missing profile reported for this entry, when there is one.
    pub missing_profile: Option<String>,
    /// The group this row belongs to.
    pub section: ManifestSection,
}

/// Which diff group a rendered row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestSection {
    /// Declared but not installed.
    Install,
    /// Installed with a version that drifted from the declaration.
    Update,
    /// Installed but not declared.
    Remove,
    /// Declared and present at the declared version.
    InSync,
    /// Declared but unresolved by any enabled repository.
    NotFound,
}

/// A plain snapshot of one manifest status, for the status banner.
#[derive(Debug, Clone)]
pub struct ManifestStatusLine {
    /// The short label shown in the banner.
    pub text: String,
    /// Whether the banner reports a problem.
    pub error: bool,
}

/// Copies the diff groups into reactive rows with their section labels.
///
/// Invalid-profile annotations follow the package name, including a name
/// with a source suffix, so every group shows the same annotation.
pub fn manifest_entry_lines(diff: &ManifestDiff) -> Vec<ManifestEntryLine> {
    let annotated = |name: &str, section| ManifestEntryLine {
        name: name.to_string(),
        current_version: None,
        new_version: None,
        missing_profile: diff.invalid_profiles.get(&base_name(name)).cloned(),
        section,
    };
    let mut rows: Vec<ManifestEntryLine> = Vec::new();
    rows.extend(diff.to_install.iter().map(|entry| ManifestEntryLine {
        missing_profile: diff.invalid_profiles.get(&base_name(&entry.name)).cloned(),
        section: ManifestSection::Install,
        name: entry.name.clone(),
        current_version: entry.current_version.clone(),
        new_version: entry.new_version.clone(),
    }));
    rows.extend(diff.to_update.iter().map(|entry| ManifestEntryLine {
        missing_profile: diff.invalid_profiles.get(&base_name(&entry.name)).cloned(),
        section: ManifestSection::Update,
        name: entry.name.clone(),
        current_version: entry.current_version.clone(),
        new_version: entry.new_version.clone(),
    }));
    rows.extend(diff.to_remove.iter().map(|entry| ManifestEntryLine {
        missing_profile: diff.invalid_profiles.get(&base_name(&entry.name)).cloned(),
        section: ManifestSection::Remove,
        name: entry.name.clone(),
        current_version: entry.current_version.clone(),
        new_version: entry.new_version.clone(),
    }));
    rows.extend(
        diff.in_sync
            .iter()
            .map(|name| annotated(name, ManifestSection::InSync)),
    );
    rows.extend(
        diff.not_found
            .iter()
            .map(|name| annotated(name, ManifestSection::NotFound)),
    );
    rows
}

/// Strips the source suffix a manager appends to an in-sync name.
///
/// The manifest key is the bare name; the suffix is only for display.
pub fn base_name(name: &str) -> String {
    name.split_once(' ')
        .map(|(bare, _)| bare.to_string())
        .unwrap_or_else(|| name.to_string())
}

/// Copies a status into the banner text the page shows.
pub fn manifest_status_line(status: &ManifestStatus) -> ManifestStatusLine {
    match status {
        ManifestStatus::Idle => ManifestStatusLine {
            text: "Idle".into(),
            error: false,
        },
        ManifestStatus::Loading => ManifestStatusLine {
            text: "Loading".into(),
            error: false,
        },
        ManifestStatus::FileMissing => ManifestStatusLine {
            text: "Manifest file is missing".into(),
            error: true,
        },
        ManifestStatus::ParseError(error) => ManifestStatusLine {
            text: format!("Parse error: {error}"),
            error: true,
        },
        ManifestStatus::Loaded(_) => ManifestStatusLine {
            text: "Loaded".into(),
            error: false,
        },
        ManifestStatus::Failed(error) => ManifestStatusLine {
            text: format!("Failed: {error}"),
            error: true,
        },
    }
}

/// Selects the rows of one diff group from the shared mirror.
pub fn lines_for(rows: &[ManifestEntryLine], section: ManifestSection) -> Vec<ManifestEntryLine> {
    rows.iter()
        .filter(|line| line.section == section)
        .cloned()
        .collect()
}

/// Whether a diff has any change that Apply could enact.
pub fn has_changes(diff: &ManifestDiff) -> bool {
    !diff.to_install.is_empty() || !diff.to_update.is_empty() || !diff.to_remove.is_empty()
}

/// Builds a title-and-body card used for status banners.
fn banner_panel(title: &str, body: impl Into<String>, color: ColorToken) -> AnyElement {
    column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::XXS,
            height: spacing::XXS,
        })
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::MD,
        })
        .corner_radius(radius::LG)
        .background(color)
        .border(1.0)
        .border_color(ColorToken("border"))
        .child(
            label(title.to_string())
                .text_size(font_size::HEADING)
                .weight(FontWeight::SEMI_BOLD),
        )
        .child(label(body.into()).text_size(font_size::SMALL))
        .into_any()
}

/// Builds an empty-state card shown while a diff is loading or idle.
fn empty_panel(title: &str) -> AnyElement {
    column()
        .width(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::Center)
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::XXL,
        })
        .child(
            label(title.to_string())
                .text_size(font_size::BODY)
                .text_color(ColorToken("text_muted")),
        )
        .into_any()
}

/// Builds the create-or-import panel shown when no manifest file exists.
fn missing_file_panel(sender: &Option<UiSender<AppMessage>>) -> AnyElement {
    let create_sender = sender.clone();
    let import_sender = sender.clone();
    column()
        .width(pct(100.0))
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::XXL,
        })
        .child(
            label("No manifest file yet")
                .text_size(font_size::HEADING)
                .weight(FontWeight::SEMI_BOLD),
        )
        .child(
            label("Create an empty manifest or import your currently installed packages.")
                .text_size(font_size::SMALL)
                .text_color(ColorToken("text_muted")),
        )
        .child(
            row()
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(missing_file_action("Create empty").on_press(move || {
                    if let Some(sender) = &create_sender {
                        let _ = sender.send(AppMessage::CreateEmptyManifest);
                    }
                }))
                .child(
                    missing_file_action("Import installed")
                        .primary()
                        .on_press(move || {
                            if let Some(sender) = &import_sender {
                                let _ = sender.send(AppMessage::ManifestImportRequest);
                            }
                        }),
                ),
        )
        .into_any()
}

/// Builds one diff group's card from a mirror filtered by section.
fn diff_section(
    title: &str,
    color: ColorToken,
    rows: &RwSignal<Vec<ManifestEntryLine>>,
    section: ManifestSection,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let count_rows = rows.clone();
    let body_rows = rows.clone();
    let section_sender = sender.clone();
    let empty_text = section == ManifestSection::Remove || section == ManifestSection::NotFound;
    column()
        .width(pct(100.0))
        .corner_radius(radius::LG)
        .background(ColorToken("surface"))
        .border(1.0)
        .border_color(ColorToken("border"))
        .child(
            row()
                .width(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::SpaceBetween)
                .padding_xy(Size {
                    width: spacing::LG,
                    height: spacing::MD,
                })
                .child(
                    label(title.to_string())
                        .text_size(font_size::HEADING)
                        .weight(FontWeight::SEMI_BOLD)
                        .text_color(color),
                )
                .child(
                    label(move || lines_for(&count_rows.get(), section).len().to_string())
                        .text_size(font_size::CAPTION)
                        .text_color(ColorToken("text_muted")),
                )
                .border_edges(Edges {
                    top: 0.0,
                    right: 0.0,
                    bottom: 1.0,
                    left: 0.0,
                })
                .border_color(ColorToken("border")),
        )
        .child(
            shown(
                {
                    let show_rows = body_rows.clone();
                    move || lines_for(&show_rows.get(), section).is_empty()
                },
                move || {
                    let text = if empty_text {
                        "Nothing here."
                    } else {
                        "Nothing to do here."
                    };
                    panel()
                        .width(pct(100.0))
                        .padding_xy(Size {
                            width: spacing::LG,
                            height: spacing::MD,
                        })
                        .child(
                            label(text)
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken("text_muted")),
                        )
                },
            )
            .column(),
        )
        .child(
            shown(
                {
                    let list_rows = body_rows.clone();
                    move || !lines_for(&list_rows.get(), section).is_empty()
                },
                {
                    let list_rows = body_rows.clone();
                    move || {
                        let rows_for_list = list_rows.clone();
                        column()
                            .width(pct(100.0))
                            .padding_xy(Size {
                                width: spacing::LG,
                                height: 0.0,
                            })
                            .child(
                                for_each(
                                    {
                                        let rows = rows_for_list.clone();
                                        move || lines_for(&rows.get(), section)
                                    },
                                    |line: &ManifestEntryLine| {
                                        format!("{:?}-{}", line.section, line.name)
                                    },
                                    {
                                        let sender = section_sender.clone();
                                        let rows_for_cards = rows_for_list.clone();
                                        move |line: ManifestEntryLine| {
                                            let key = line.name.clone();
                                            entry_card(
                                                &key,
                                                section,
                                                color,
                                                &rows_for_cards,
                                                &sender,
                                            )
                                        }
                                    },
                                )
                                .column()
                                .width(pct(100.0)),
                            )
                    }
                },
            )
            .column(),
        )
        .into_any()
}

/// Builds one entry card that reads its row from the mirror on every repaint.
///
/// A row that keeps its key across a reload keeps its mounted element, so the
/// name, profile note and version chips are all read inside bindings. The
/// actions address the bare manifest name, never the displayed source suffix.
fn entry_card(
    key: &str,
    section: ManifestSection,
    color: ColorToken,
    rows: &RwSignal<Vec<ManifestEntryLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let name = key.to_string();
    let edit_sender = sender.clone();
    let remove_sender = sender.clone();
    let select_sender = sender.clone();

    let edit_name = base_name(key);
    let remove_name = base_name(key);
    let select_name = base_name(key);

    let tint = tint_tokens(color);
    let separator_rows = rows.clone();
    let separator_key = name.clone();
    let display_name = rows.clone();
    let display_key = name.clone();
    let mut card = row()
        .width(pct(100.0))
        .min_width(px(0.0))
        .align_items(Align::Center)
        .padding_xy(Size {
            width: 0.0,
            height: spacing::SM,
        })
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .border_edges(move || {
            let last = lines_for(&separator_rows.get(), section)
                .last()
                .is_some_and(|line| line.name == separator_key);
            Edges {
                top: 0.0,
                right: 0.0,
                bottom: if last { 0.0 } else { 1.0 },
                left: 0.0,
            }
        })
        .border_color(ColorToken::BORDER)
        .child(
            label(move || {
                display_name
                    .get()
                    .into_iter()
                    .find(|line| line.name == display_key)
                    .map(|line| line.name)
                    .unwrap_or_else(|| display_key.clone())
            })
            .text_size(font_size::BODY)
            .weight(FontWeight::MEDIUM)
            .min_width(px(0.0))
            .max_lines(Some(1))
            .grow(1.0),
        );

    let profile_rows_when = rows.clone();
    let profile_key_when = name.clone();
    card = card.child(shown(
        move || {
            profile_rows_when
                .get()
                .into_iter()
                .find(|line| line.name == profile_key_when)
                .and_then(|line| line.missing_profile)
                .is_some()
        },
        {
            let profile_rows = rows.clone();
            let profile_key = name.clone();
            move || {
                let profile_rows = profile_rows.clone();
                let profile_key = profile_key.clone();
                panel()
                    .padding_xy(Size {
                        width: spacing::XS,
                        height: spacing::XXXS,
                    })
                    .corner_radius(radius::SM)
                    .background(ColorToken("warning_faint"))
                    .border(1.0)
                    .border_color(ColorToken("warning_soft"))
                    .child(
                        label(move || {
                            let missing = profile_rows
                                .get()
                                .into_iter()
                                .find(|line| line.name == profile_key)
                                .and_then(|line| line.missing_profile)
                                .unwrap_or_default();
                            format!("profile {missing} missing")
                        })
                        .text_size(font_size::CAPTION)
                        .weight(FontWeight::MEDIUM)
                        .text_color(ColorToken("warning")),
                    )
            }
        },
    ));

    if matches!(section, ManifestSection::Install) {
        let version_rows = rows.clone();
        let version_key = name.clone();
        card = card.child(shown(
            {
                let version_rows = version_rows.clone();
                let version_key = version_key.clone();
                move || {
                    version_rows
                        .get()
                        .into_iter()
                        .find(|line| line.name == version_key)
                        .and_then(|line| line.new_version.or(line.current_version))
                        .is_some()
                }
            },
            {
                let version_rows = version_rows.clone();
                let version_key = version_key.clone();
                move || {
                    let version_rows = version_rows.clone();
                    let version_key = version_key.clone();
                    panel()
                        .padding_xy(Size {
                            width: spacing::XS,
                            height: spacing::XXXS,
                        })
                        .corner_radius(radius::SM)
                        .background(tint.0)
                        .border(1.0)
                        .border_color(tint.1)
                        .child(
                            label(move || {
                                version_rows
                                    .get()
                                    .into_iter()
                                    .find(|line| line.name == version_key)
                                    .and_then(|line| line.new_version.or(line.current_version))
                                    .unwrap_or_default()
                            })
                            .text_size(font_size::CAPTION)
                            .weight(FontWeight::MEDIUM)
                            .text_color(color),
                        )
                }
            },
        ));
        let latest_rows = rows.clone();
        let latest_key = name.clone();
        card = card.child(shown(
            move || {
                latest_rows
                    .get()
                    .into_iter()
                    .find(|line| line.name == latest_key)
                    .and_then(|line| line.new_version.or(line.current_version))
                    .is_none()
            },
            || {
                label("latest")
                    .text_size(font_size::CAPTION)
                    .text_color(ColorToken("text_muted"))
            },
        ));
    }

    if matches!(section, ManifestSection::Update) {
        let current_rows = rows.clone();
        let current_key = name.clone();
        card = card.child(shown(
            {
                let current_rows = current_rows.clone();
                let current_key = current_key.clone();
                move || {
                    current_rows
                        .get()
                        .into_iter()
                        .find(|line| line.name == current_key)
                        .and_then(|line| line.current_version)
                        .is_some()
                }
            },
            {
                let current_rows = current_rows.clone();
                let current_key = current_key.clone();
                move || {
                    let current_rows = current_rows.clone();
                    let current_key = current_key.clone();
                    row()
                        .child(
                            panel()
                                .padding_xy(Size {
                                    width: spacing::XS,
                                    height: spacing::XXXS,
                                })
                                .corner_radius(radius::SM)
                                .background(ColorToken::SURFACE)
                                .border(1.0)
                                .border_color(ColorToken::BORDER)
                                .child(
                                    label(move || {
                                        current_rows
                                            .get()
                                            .into_iter()
                                            .find(|line| line.name == current_key)
                                            .and_then(|line| line.current_version)
                                            .unwrap_or_default()
                                    })
                                    .text_size(font_size::CAPTION)
                                    .weight(FontWeight::MEDIUM)
                                    .text_color(ColorToken::TEXT_MUTED),
                                ),
                        )
                        .child(
                            label("→".to_string())
                                .text_size(font_size::SMALL)
                                .text_color(ColorToken("text_muted")),
                        )
                }
            },
        ));
        let new_rows = rows.clone();
        let new_key = name.clone();
        card = card.child(shown(
            {
                let new_rows = new_rows.clone();
                let new_key = new_key.clone();
                move || {
                    new_rows
                        .get()
                        .into_iter()
                        .find(|line| line.name == new_key)
                        .and_then(|line| line.new_version)
                        .is_some()
                }
            },
            {
                let new_rows = new_rows.clone();
                let new_key = new_key.clone();
                move || {
                    let new_rows = new_rows.clone();
                    let new_key = new_key.clone();
                    panel()
                        .padding_xy(Size {
                            width: spacing::XS,
                            height: spacing::XXXS,
                        })
                        .corner_radius(radius::SM)
                        .background(tint.0)
                        .border(1.0)
                        .border_color(tint.1)
                        .child(
                            label(move || {
                                new_rows
                                    .get()
                                    .into_iter()
                                    .find(|line| line.name == new_key)
                                    .and_then(|line| line.new_version)
                                    .unwrap_or_default()
                            })
                            .text_size(font_size::CAPTION)
                            .weight(FontWeight::MEDIUM)
                            .text_color(color),
                        )
                }
            },
        ));
    }

    if matches!(section, ManifestSection::Remove) {
        let current_rows = rows.clone();
        let current_key = name.clone();
        card = card.child(shown(
            {
                let current_rows = current_rows.clone();
                let current_key = current_key.clone();
                move || {
                    current_rows
                        .get()
                        .into_iter()
                        .find(|line| line.name == current_key)
                        .and_then(|line| line.current_version)
                        .is_some()
                }
            },
            {
                let current_rows = current_rows.clone();
                let current_key = current_key.clone();
                move || {
                    let current_rows = current_rows.clone();
                    let current_key = current_key.clone();
                    panel()
                        .padding_xy(Size {
                            width: spacing::XS,
                            height: spacing::XXXS,
                        })
                        .corner_radius(radius::SM)
                        .background(ColorToken::SURFACE)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .child(
                            label(move || {
                                current_rows
                                    .get()
                                    .into_iter()
                                    .find(|line| line.name == current_key)
                                    .and_then(|line| line.current_version)
                                    .unwrap_or_default()
                            })
                            .text_size(font_size::CAPTION)
                            .weight(FontWeight::MEDIUM)
                            .text_color(ColorToken::TEXT_MUTED),
                        )
                }
            },
        ));
    }

    if !matches!(section, ManifestSection::Remove) {
        card = card.child(
            panel()
                .padding_xy(Size {
                    width: spacing::SM,
                    height: spacing::XXS,
                })
                .corner_radius(radius::SM)
                .border(1.0)
                .border_color(ColorToken::BORDER)
                .background(ColorToken::SURFACE)
                .cursor(Cursor::Pointer)
                .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                .on_press(move || {
                    if let Some(sender) = &edit_sender {
                        let _ = sender.send(AppMessage::ManifestEditOpen {
                            name: edit_name.clone(),
                        });
                    }
                })
                .child(label("Edit").text_size(font_size::CAPTION)),
        );
    }
    card = card.child(
        panel()
            .padding_xy(Size {
                width: spacing::SM,
                height: spacing::XXS,
            })
            .corner_radius(radius::SM)
            .border(1.0)
            .border_color(ColorToken("danger_soft"))
            .background(ColorToken("danger_faint"))
            .cursor(Cursor::Pointer)
            .hover(|style| style.background(ColorToken("danger_soft")))
            .on_press(move || {
                if let Some(sender) = &remove_sender {
                    let _ = sender.send(AppMessage::ManifestRemoveRequest {
                        name: remove_name.clone(),
                    });
                }
            })
            .child(
                label("Remove")
                    .text_size(font_size::CAPTION)
                    .text_color(ColorToken("danger")),
            ),
    );

    card.on_press(move || {
        if let Some(sender) = &select_sender {
            let _ = sender.send(AppMessage::SelectManifestEntry {
                name: select_name.clone(),
            });
        }
    })
    .into_any()
}

/// Builds one of the actions offered when the manifest file is missing.
fn missing_file_action(text: &'static str) -> Element<Panel> {
    labeled_button(
        label(text)
            .text_size(font_size::SMALL)
            .weight(FontWeight::MEDIUM),
    )
    .accessible_label(text)
    .padding_xy(Size {
        width: spacing::LG,
        height: spacing::XS,
    })
    .corner_radius(radius::MD)
    .border(1.0)
    .border_color(ColorToken::BORDER)
    .hover(|style| style.background(ColorToken::SURFACE_HOVER))
}

/// Builds the detail panel for the selected manifest entry.
///
/// Every field reads the snapshot mirror inside a binding, so selecting a
/// second entry repaints the open panel instead of leaving the first one on
/// screen. Fields that are empty on the new selection disappear through a
/// visibility binding rather than a mount-time branch.
fn render_manifest_detail(
    snapshot: &RwSignal<Option<ManifestEntrySnapshot>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let close_sender = sender.clone();
    let name = snapshot.clone();
    let mut body = column()
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(
            row()
                .width(pct(100.0))
                .align_items(Align::Center)
                .justify_content(Justify::SpaceBetween)
                .child(
                    label(move || name.get().map(|snap| snap.name).unwrap_or_default())
                        .text_size(font_size::HEADING)
                        .weight(FontWeight::SEMI_BOLD),
                )
                .child(
                    sized_button("Close", font_size::CAPTION)
                        .padding_xy(Size {
                            width: spacing::SM,
                            height: spacing::XXS,
                        })
                        .corner_radius(radius::SM)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                        .on_press(move || {
                            if let Some(sender) = &close_sender {
                                let _ = sender.send(AppMessage::ClearManifestSelection);
                            }
                        }),
                ),
        );

    body = body.child(detail_field("Version", {
        let version = snapshot.clone();
        move || {
            let snap = version.get().unwrap_or_default();
            if snap.version.is_empty() {
                "*".to_string()
            } else {
                snap.version
            }
        }
    }));
    for (title, get) in [
        ("Repository", field_getter(snapshot, |snap| &snap.repo)),
        ("URL", field_getter(snapshot, |snap| &snap.url)),
        ("GitHub", field_getter(snapshot, |snap| &snap.github)),
        ("GitLab", field_getter(snapshot, |snap| &snap.gitlab)),
        (
            "Asset pattern",
            field_getter(snapshot, |snap| &snap.asset_pattern),
        ),
        (
            "Tag pattern",
            field_getter(snapshot, |snap| &snap.tag_pattern),
        ),
        ("Profile", field_getter(snapshot, |snap| &snap.profile)),
        (
            "Install patterns",
            field_getter(snapshot, |snap| &snap.install_patterns),
        ),
        (
            "Build commands",
            field_getter(snapshot, |snap| &snap.build_commands),
        ),
        (
            "Build dependencies",
            field_getter(snapshot, |snap| &snap.build_dependencies),
        ),
    ] {
        body = body.child(shown(
            {
                let text = get.clone();
                move || !text().is_empty()
            },
            {
                let text = get.clone();
                move || {
                    let text = text.clone();
                    detail_field(title, move || text())
                }
            },
        ));
    }

    let pinned = snapshot.clone();
    let prerelease = snapshot.clone();
    let binary_only = snapshot.clone();
    let flags_shown = snapshot.clone();
    body = body.child(shown(
        move || {
            let snap = flags_shown.get().unwrap_or_default();
            snap.pinned || snap.include_prerelease || snap.binary_only
        },
        move || {
            let mut block = column()
                .gap(Size {
                    width: spacing::XXXS,
                    height: spacing::XXXS,
                })
                .child(
                    label("FLAGS")
                        .text_size(font_size::CAPTION)
                        .text_color(ColorToken("text_muted"))
                        .weight(FontWeight::SEMI_BOLD),
                );
            let pinned = pinned.clone();
            let prerelease = prerelease.clone();
            let binary_only = binary_only.clone();
            block = block.child(shown(
                move || pinned.get().is_some_and(|snap| snap.pinned),
                || label("Pinned: on").text_size(font_size::SMALL),
            ));
            block = block.child(shown(
                move || prerelease.get().is_some_and(|snap| snap.include_prerelease),
                || label("Include prereleases: on").text_size(font_size::SMALL),
            ));
            block = block.child(shown(
                move || binary_only.get().is_some_and(|snap| snap.binary_only),
                || label("Binary only: on").text_size(font_size::SMALL),
            ));
            block
        },
    ));

    panel()
        .width(px(360.0))
        .min_width(px(220.0))
        .height(pct(100.0))
        .border(1.0)
        .border_color(ColorToken("border"))
        .child(scroll(column().padding(px(spacing::XL)).child(body)))
        .into_any()
}

/// Returns a cloneable getter for one string field of the detail mirror.
fn field_getter(
    snapshot: &RwSignal<Option<ManifestEntrySnapshot>>,
    pick: fn(&ManifestEntrySnapshot) -> &String,
) -> std::rc::Rc<dyn Fn() -> String> {
    let snapshot = snapshot.clone();
    std::rc::Rc::new(move || {
        snapshot
            .get()
            .map(|snap| pick(&snap).clone())
            .unwrap_or_default()
    })
}

/// Builds one label-and-value block whose value follows a reactive getter.
fn detail_field(title: &str, value: impl Fn() -> String + 'static) -> AnyElement {
    column()
        .gap(Size {
            width: spacing::XXXS,
            height: spacing::XXXS,
        })
        .child(
            label(title.to_uppercase())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken("text_muted"))
                .weight(FontWeight::SEMI_BOLD),
        )
        .child(label(value).text_size(font_size::SMALL))
        .into_any()
}

/// Builds the twelve-field, three-flag manifest entry editor.
///
/// Each input is a mirror signal owned by the overlay, so Save collects the
/// latest text the person typed. The mirror is seeded from the state's edit
/// record by [`crate::app::overlays`] before this builder is called.
pub fn manifest_edit_form(
    edit: &ManifestEditModal,
    fields: &[RwSignal<String>; 12],
    flags: &[RwSignal<bool>; 3],
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let title = match &edit.kind {
        ManifestEditKind::Add => "Add package to manifest".to_string(),
        ManifestEditKind::Edit(name) => format!("Edit {name}"),
    };
    let editing = match &edit.kind {
        ManifestEditKind::Add => None,
        ManifestEditKind::Edit(name) => Some(name.clone()),
    };
    let specs: [(&str, &RwSignal<String>, &str); 12] = [
        ("Name", &fields[0], "package name"),
        ("Version", &fields[1], "version (* for latest)"),
        ("Repository", &fields[2], "optional repository name"),
        ("Download URL", &fields[3], "direct download URL"),
        ("GitHub repository", &fields[4], "owner/repo on GitHub"),
        ("GitLab repository", &fields[5], "owner/repo on GitLab"),
        ("Asset pattern", &fields[6], "*linux*.AppImage"),
        ("Tag pattern", &fields[7], "v*-stable"),
        ("Build commands", &fields[8], "one command per line"),
        ("Build dependencies", &fields[9], "gcc, make, pkg-config"),
        ("Install patterns", &fields[10], "*.AppImage, *.tar.gz"),
        ("Profile", &fields[11], "profile name"),
    ];
    let mut body = column().width(pct(100.0)).gap(Size {
        width: spacing::SM,
        height: spacing::SM,
    });
    for (index, (name, signal, placeholder)) in specs.into_iter().enumerate() {
        let input = if index == 8 {
            text_area(signal.clone())
                .min_lines(4)
                .placeholder(placeholder.to_string())
                .into_any()
        } else {
            let input = text_input(signal.clone()).placeholder(placeholder.to_string());
            if index == 0 {
                input.autofocus().into_any()
            } else {
                input.into_any()
            }
        };
        body = body.child(
            column()
                .gap(Size {
                    width: spacing::XXXS,
                    height: spacing::XXXS,
                })
                .child(
                    label(name.to_string())
                        .text_size(font_size::CAPTION)
                        .text_color(ColorToken("text_muted")),
                )
                .child(input),
        );
    }
    body = body
        .child(checkbox("Include prereleases", flags[0].clone()))
        .child(checkbox("Pinned", flags[1].clone()))
        .child(checkbox("Binary only", flags[2].clone()));

    let save_sender = sender.clone();
    let save_fields = fields.clone();
    let save_flags = flags.clone();
    let cancel_sender = sender.clone();
    column()
        .width(px(crate::app::overlays::SETTINGS_EDIT_WIDTH))
        .max_height(px(720.0))
        .background(ColorToken("surface"))
        .border(1.0)
        .border_color(ColorToken("border"))
        .corner_radius(radius::LG)
        .gap(Size {
            width: spacing::LG,
            height: spacing::LG,
        })
        .child(
            column()
                .width(pct(100.0))
                .padding_xy(Size {
                    width: spacing::XXL,
                    height: spacing::LG,
                })
                .child(label(title).text_size(font_size::HEADING)),
        )
        .child(
            scroll(body)
                .width(pct(100.0))
                .grow(1.0)
                .min_height(px(0.0))
                .padding(px(spacing::XXL)),
        )
        .child(
            row()
                .width(pct(100.0))
                .justify_content(Justify::End)
                .padding_xy(Size {
                    width: spacing::XXL,
                    height: spacing::LG,
                })
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    dialog_button("Cancel", font_size::HEADING).on_press(move || {
                        if let Some(sender) = &cancel_sender {
                            let _ = sender.send(AppMessage::DismissEscape {
                                item: crate::app::EscapeTarget::ManifestEdit,
                            });
                        }
                    }),
                )
                .child(
                    primary_dialog_button("Save", font_size::HEADING).on_press(move || {
                        if let Some(sender) = &save_sender {
                            let values = save_fields.clone().map(|signal| signal.get());
                            let _ = sender.send(AppMessage::ApplyManifestEdit {
                                editing: editing.clone(),
                                fields: values,
                                include_prerelease: save_flags[0].get(),
                                pinned: save_flags[1].get(),
                                binary_only: save_flags[2].get(),
                            });
                        }
                    }),
                ),
        )
        .into_any()
}

/// Builds the Manifest page from the state and its signal mirrors.
///
/// The header offers Reload, Add package, Import installed and Apply. Apply
/// stays disabled until a loaded diff has a change and no work is in flight.
/// The body switches between the loading, missing-file, parse-error,
/// load-error and diff panels using the status mirror. Every count, card and
/// chip reads a mirror inside a binding, so a message that changes one part
/// of the manifest repaints only the part that shows it.
pub fn render_manifest(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let sender = state.ui_sender.clone();

    let status = signals.manifest_status.clone();
    let path = signals.manifest_path.clone();
    let prune = signals.manifest_prune.clone();
    let applying = signals.manifest_applying.clone();
    let rows = signals.manifest_rows.clone();
    let changed = signals.manifest_has_changes.clone();
    let report = signals.manifest_last_report.clone();
    let apply_error = signals.manifest_apply_error.clone();
    let save_error = signals.manifest_save_error.clone();
    let detail = signals.manifest_detail.clone();

    let first_load_sender = sender.clone();
    let first_load_status = status.clone();
    smudge::core::reactive::RenderEffect::new(move || {
        if first_load_status.get() == "Idle" {
            if let Some(sender) = &first_load_sender {
                let _ = sender.send(AppMessage::ManifestReload);
            }
        }
    });

    let reload_sender = sender.clone();
    let add_sender = sender.clone();
    let import_sender = sender.clone();
    let apply_sender = sender.clone();
    let apply_changed = changed.clone();
    let apply_applying = applying.clone();
    let apply_disabled_applying = applying.clone();
    let apply_status = status.clone();
    let reload_label = status.clone();

    let header = row()
        .width(pct(100.0))
        .align_items(Align::Start)
        .justify_content(Justify::SpaceBetween)
        .child(
            column()
                .gap(Size { width: spacing::XXS, height: spacing::XXS })
                .child(label("Manifest").text_size(font_size::TITLE).weight(FontWeight::SEMI_BOLD))
                .child(
                    label("Reconciles your manifest with what is installed. For new upstream releases, see the Updates view.")
                        .text_size(font_size::SMALL)
                        .text_color(ColorToken("text_muted")),
                ),
        )
        .child(
            row()
                .shrink(0.0)
                .gap(Size {
                    width: spacing::SM,
                    height: spacing::SM,
                })
                .child(
                    panel()
                        .padding_xy(Size {
                            width: spacing::LG,
                            height: spacing::SM,
                        })
                        .corner_radius(radius::MD)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .background(ColorToken::SURFACE)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &reload_sender {
                                let _ = sender.send(AppMessage::ReloadManifest);
                            }
                        })
                        .child(
                            label(move || {
                                if reload_label.get() == "Loading" {
                                    "Reloading…".to_string()
                                } else {
                                    "Reload".to_string()
                                }
                            })
                            .text_size(font_size::SMALL)
                            .weight(FontWeight::MEDIUM),
                        ),
                )
                .child(
                    panel()
                        .padding_xy(Size {
                            width: spacing::LG,
                            height: spacing::SM,
                        })
                        .corner_radius(radius::MD)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .background(ColorToken::SURFACE)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &add_sender {
                                let _ = sender.send(AppMessage::ManifestAdd);
                            }
                        })
                        .child(
                            label("Add package")
                                .text_size(font_size::SMALL)
                                .weight(FontWeight::MEDIUM),
                        ),
                )
                .child(
                    panel()
                        .padding_xy(Size {
                            width: spacing::LG,
                            height: spacing::SM,
                        })
                        .corner_radius(radius::MD)
                        .border(1.0)
                        .border_color(ColorToken::BORDER)
                        .background(ColorToken::SURFACE)
                        .cursor(Cursor::Pointer)
                        .on_press(move || {
                            if let Some(sender) = &import_sender {
                                let _ = sender.send(AppMessage::ManifestImportRequest);
                            }
                        })
                        .child(
                            label("Import installed")
                                .text_size(font_size::SMALL)
                                .weight(FontWeight::MEDIUM),
                        ),
                )
                .child(
                    panel()
                        .padding_xy(Size {
                            width: spacing::LG,
                            height: spacing::SM,
                        })
                        .corner_radius(radius::MD)
                        .border(1.0)
                        .border_color(ColorToken::ACCENT)
                        .background(ColorToken::ACCENT)
                        .cursor(Cursor::Pointer)
                        .disabled(move || {
                            !apply_changed.get()
                                || apply_disabled_applying.get()
                                || apply_status.get() == "Loading"
                        })
                        .on_press(move || {
                            if let Some(sender) = &apply_sender {
                                let _ = sender.send(AppMessage::ManifestApplyRequest);
                            }
                        })
                        .child(
                            label(move || {
                                if apply_applying.get() {
                                    "Applying…".to_string()
                                } else {
                                    "Apply".to_string()
                                }
                            })
                            .text_size(font_size::SMALL)
                            .weight(FontWeight::MEDIUM)
                            .text_color(ColorToken::ACCENT_TEXT),
                        ),
                ),
        );

    let prune_sender = sender.clone();
    let prune_track = prune.clone();
    let prune_thumb = prune.clone();
    let prune_row = row()
        .width(pct(100.0))
        .align_items(Align::Center)
        .justify_content(Justify::SpaceBetween)
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(
            column()
                .gap(Size {
                    width: spacing::XXXS,
                    height: spacing::XXXS,
                })
                .child(
                    label("Prune")
                        .text_size(font_size::BODY)
                        .weight(FontWeight::MEDIUM),
                )
                .child(
                    label("When on, Apply removes undeclared packages from the system.")
                        .text_size(font_size::CAPTION)
                        .text_color(ColorToken("text_muted")),
                )
                .grow(1.0),
        )
        .child(
            row()
                .width(px(34.0))
                .height(px(20.0))
                .padding(px(2.0))
                .corner_radius(radius::FULL)
                .background(move || {
                    if prune_track.get() {
                        ColorToken("accent").into()
                    } else {
                        ColorToken("border").into()
                    }
                })
                .justify_content(move || {
                    if prune_thumb.get() {
                        Justify::End
                    } else {
                        Justify::Start
                    }
                })
                .on_press(move || {
                    if let Some(sender) = &prune_sender {
                        let _ = sender.send(AppMessage::ToggleManifestPrune);
                    }
                })
                .child(
                    panel()
                        .width(px(16.0))
                        .height(px(16.0))
                        .corner_radius(radius::FULL)
                        .background(Color::WHITE),
                ),
        );

    let path_card = column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .padding_xy(Size {
            width: spacing::LG,
            height: spacing::MD,
        })
        .corner_radius(radius::LG)
        .background(ColorToken("surface"))
        .border(1.0)
        .border_color(ColorToken("border"))
        .child(
            column()
                .gap(Size {
                    width: spacing::XXXS,
                    height: spacing::XXXS,
                })
                .child(
                    label("STATE FILE")
                        .text_size(font_size::CAPTION)
                        .weight(FontWeight::SEMI_BOLD)
                        .text_color(ColorToken("text_muted")),
                )
                .child(
                    label(move || {
                        path.get()
                            .unwrap_or_else(|| "~/.config/soar/packages.toml".to_string())
                    })
                    .text_size(font_size::SMALL),
                ),
        )
        .child(
            panel()
                .width(pct(100.0))
                .height(px(1.0))
                .background(ColorToken("border")),
        )
        .child(prune_row);

    let mut content = column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::LG,
            height: spacing::LG,
        })
        .child(header)
        .child(path_card);

    let report_hidden = report.clone();
    let report_background = report.clone();
    let report_border = report.clone();
    let report_text = report.clone();
    content = content.child(
        panel()
            .width(pct(100.0))
            .padding_xy(Size {
                width: spacing::LG,
                height: spacing::SM,
            })
            .corner_radius(radius::MD)
            .border(1.0)
            .hidden(move || report_hidden.get().is_none())
            .background(move || {
                if report_background
                    .get()
                    .is_some_and(|report| report.failed > 0)
                {
                    ColorToken("danger_faint").into()
                } else {
                    ColorToken("success_faint").into()
                }
            })
            .border_color(move || {
                if report_border.get().is_some_and(|report| report.failed > 0) {
                    ColorToken("danger_soft").into()
                } else {
                    ColorToken("success_soft").into()
                }
            })
            .child(
                label(move || {
                    let value = report_text.get().unwrap_or_default();
                    if value.failed > 0 {
                        format!(
                            "Last apply: {} installed, {} updated, {} removed, {} failed",
                            value.installed, value.updated, value.removed, value.failed
                        )
                    } else {
                        format!(
                            "Last apply: {} installed, {} updated, {} removed",
                            value.installed, value.updated, value.removed
                        )
                    }
                })
                .text_size(font_size::SMALL),
            ),
    );

    let apply_error_hidden = apply_error.clone();
    let apply_error_text = apply_error.clone();
    content = content.child(
        panel()
            .width(pct(100.0))
            .padding_xy(Size {
                width: spacing::LG,
                height: spacing::SM,
            })
            .corner_radius(radius::MD)
            .background(ColorToken("danger_faint"))
            .border(1.0)
            .border_color(ColorToken("danger_soft"))
            .hidden(move || apply_error_hidden.get().is_none())
            .child(
                label(move || {
                    format!(
                        "Apply failed: {}",
                        apply_error_text.get().unwrap_or_default()
                    )
                })
                .text_size(font_size::SMALL)
                .text_color(ColorToken("danger")),
            ),
    );

    let save_error_hidden = save_error.clone();
    let save_error_text = save_error.clone();
    content = content.child(
        panel()
            .width(pct(100.0))
            .padding_xy(Size {
                width: spacing::LG,
                height: spacing::SM,
            })
            .corner_radius(radius::MD)
            .background(ColorToken("danger_faint"))
            .border(1.0)
            .border_color(ColorToken("danger_soft"))
            .hidden(move || save_error_hidden.get().is_none())
            .child(
                label(move || {
                    format!("Save failed: {}", save_error_text.get().unwrap_or_default())
                })
                .text_size(font_size::SMALL)
                .text_color(ColorToken("danger")),
            ),
    );

    content = content.child(render_manifest_body(&status, &rows, sender.clone()));

    let detail_when = detail.clone();
    let body_row = row()
        .width(pct(100.0))
        .grow(1.0)
        .min_width(px(0.0))
        .min_height(px(0.0))
        .child(
            scroll(
                column()
                    .padding(px(spacing::XL))
                    .width(pct(100.0))
                    .min_width(px(0.0))
                    .child(content),
            )
            .width(pct(100.0))
            .grow(1.0)
            .min_width(px(0.0))
            .min_height(px(0.0)),
        )
        .child(
            shown(move || detail_when.get().is_some(), {
                let detail_snapshot = detail.clone();
                let detail_sender = sender.clone();
                move || render_manifest_detail(&detail_snapshot, &detail_sender)
            })
            .row(),
        );

    body_row.into_any()
}

/// Builds the body below the path card from the status and diff mirrors.
fn render_manifest_body(
    status: &RwSignal<String>,
    rows: &RwSignal<Vec<ManifestEntryLine>>,
    sender: Option<UiSender<AppMessage>>,
) -> AnyElement {
    let loading_when = status.clone();
    let loading = shown(
        move || {
            let text = loading_when.get();
            text == "Idle" || text == "Loading"
        },
        {
            let loading_status = status.clone();
            move || {
                let text = loading_status.get();
                empty_panel(if text == "Loading" {
                    "Reading manifest…"
                } else {
                    "Loading manifest…"
                })
            }
        },
    );

    let missing_when = status.clone();
    let missing = shown(move || missing_when.get() == "Manifest file is missing", {
        let missing_sender = sender.clone();
        move || missing_file_panel(&missing_sender)
    });

    let parse_when = status.clone();
    let parse_error = shown(move || parse_when.get().starts_with("Parse error: "), {
        let parse_status = status.clone();
        move || {
            let text = parse_status.get();
            let body = text
                .strip_prefix("Parse error: ")
                .unwrap_or(&text)
                .to_string();
            banner_panel("Manifest parse error", body, ColorToken("danger"))
        }
    });

    let failed_when = status.clone();
    let failed = shown(move || failed_when.get().starts_with("Failed: "), {
        let failed_status = status.clone();
        move || {
            let text = failed_status.get();
            let body = text.strip_prefix("Failed: ").unwrap_or(&text).to_string();
            banner_panel("Failed to load manifest", body, ColorToken("danger"))
        }
    });

    let loaded_when = status.clone();
    let diff_rows = rows.clone();
    let diff_sender = sender.clone();
    let loaded = shown(
        move || loaded_when.get() == "Loaded",
        move || {
            let rows_for_body = diff_rows.clone();
            render_diff_sections(&rows_for_body, &diff_sender)
        },
    );

    column()
        .width(pct(100.0))
        .child(loading)
        .child(missing)
        .child(parse_error)
        .child(failed)
        .child(loaded)
        .into_any()
}

/// Builds the summary chips and the five diff-group cards.
fn render_diff_sections(
    rows: &RwSignal<Vec<ManifestEntryLine>>,
    sender: &Option<UiSender<AppMessage>>,
) -> AnyElement {
    let chips_when = rows.clone();
    let chip_row = row()
        .width(pct(100.0))
        .wrap(true)
        .gap(Size {
            width: spacing::SM,
            height: spacing::SM,
        })
        .child(summary_chip_dynamic(
            "missing",
            &chips_when,
            ManifestSection::Install,
            ColorToken("accent"),
        ))
        .child(summary_chip_dynamic(
            "drifted",
            &chips_when,
            ManifestSection::Update,
            ColorToken("warning"),
        ))
        .child(summary_chip_dynamic(
            "undeclared",
            &chips_when,
            ManifestSection::Remove,
            ColorToken("danger"),
        ))
        .child(summary_chip_dynamic(
            "in sync",
            &chips_when,
            ManifestSection::InSync,
            ColorToken("success"),
        ))
        .child(summary_chip_dynamic(
            "unresolved",
            &chips_when,
            ManifestSection::NotFound,
            ColorToken("text_muted"),
        ));

    let mut sections = column()
        .width(pct(100.0))
        .gap(Size {
            width: spacing::MD,
            height: spacing::MD,
        })
        .child(chip_row);

    sections = sections.child(diff_section(
        "Declared but not installed",
        ColorToken("accent"),
        rows,
        ManifestSection::Install,
        sender,
    ));
    sections = sections.child(diff_section(
        "Installed version drifted from manifest",
        ColorToken("warning"),
        rows,
        ManifestSection::Update,
        sender,
    ));
    sections = sections.child(diff_section(
        "Installed but not declared",
        ColorToken("danger"),
        rows,
        ManifestSection::Remove,
        sender,
    ));
    sections = sections.child(diff_section(
        "In sync",
        ColorToken("success"),
        rows,
        ManifestSection::InSync,
        sender,
    ));
    sections = sections.child(diff_section(
        "Unresolved by any repo",
        ColorToken("text_muted"),
        rows,
        ManifestSection::NotFound,
        sender,
    ));
    sections.into_any()
}

/// Picks the faint fill and soft edge that go with a section's colour.
fn tint_tokens(color: ColorToken) -> (ColorToken, ColorToken) {
    match color.0 {
        "success" => (ColorToken("success_faint"), ColorToken("success_soft")),
        "danger" | "error" => (ColorToken("danger_faint"), ColorToken("danger_soft")),
        "warning" => (ColorToken("warning_faint"), ColorToken("warning_soft")),
        "text_muted" => (ColorToken::SURFACE, ColorToken::BORDER),
        _ => (ColorToken("primary_faint"), ColorToken("primary_soft")),
    }
}

/// Builds a summary count that follows its section's mirror.
fn summary_chip_dynamic(
    label_text: &str,
    rows: &RwSignal<Vec<ManifestEntryLine>>,
    section: ManifestSection,
    color: ColorToken,
) -> AnyElement {
    let (background, border) = tint_tokens(color);
    let count_rows = rows.clone();
    panel()
        .padding_xy(Size {
            width: spacing::MD,
            height: spacing::XXS,
        })
        .corner_radius(radius::MD)
        .background(background)
        .border(1.0)
        .border_color(border)
        .align_items(Align::Center)
        .gap(Size {
            width: spacing::XS,
            height: spacing::XS,
        })
        .child(
            label(move || lines_for(&count_rows.get(), section).len().to_string())
                .text_size(font_size::BODY)
                .weight(FontWeight::SEMI_BOLD)
                .text_color(color),
        )
        .child(
            label(label_text.to_string())
                .text_size(font_size::CAPTION)
                .text_color(ColorToken("text_muted")),
        )
        .into_any()
}

#[cfg(test)]
/// Tests for manifest rendering classification and confirmation strings.
mod render_tests {
    use super::{
        ManifestEntryLine, ManifestSection, base_name, has_changes, lines_for, manifest_entry_lines,
    };
    use crate::views::manifest::{ManifestDiff, ManifestEntry};
    use std::collections::HashMap;

    /// Copies a name into a diff entry for a classification fixture.
    fn entry(name: &str) -> ManifestEntry {
        ManifestEntry {
            name: name.to_string(),
            ..Default::default()
        }
    }

    /// Every diff group classifies its entries and reports its annotations.
    #[test]
    fn diff_entries_are_classified_into_their_five_groups() {
        let mut invalid_profiles = HashMap::new();
        invalid_profiles.insert("drifted".to_string(), "gaming".to_string());
        let diff = ManifestDiff {
            to_install: vec![entry("missing-one")],
            to_update: vec![entry("drifted")],
            to_remove: vec![entry("extra")],
            in_sync: vec!["steady (local)".to_string()],
            not_found: vec!["gone".to_string()],
            invalid_profiles,
        };

        let rows = manifest_entry_lines(&diff);
        assert_eq!(rows.len(), 5);
        assert_eq!(lines_for(&rows, ManifestSection::Install).len(), 1);
        assert_eq!(lines_for(&rows, ManifestSection::Update).len(), 1);
        assert_eq!(lines_for(&rows, ManifestSection::Remove).len(), 1);
        assert_eq!(lines_for(&rows, ManifestSection::InSync).len(), 1);
        assert_eq!(lines_for(&rows, ManifestSection::NotFound).len(), 1);

        let drifted = rows
            .iter()
            .find(|line| line.name == "drifted")
            .expect("the drifted row exists");
        assert_eq!(drifted.section, ManifestSection::Update);
        assert_eq!(drifted.missing_profile.as_deref(), Some("gaming"));
        let steady = rows
            .iter()
            .find(|line| line.section == ManifestSection::InSync)
            .expect("the in-sync row exists");
        assert_eq!(steady.missing_profile, None);
    }

    /// A displayed source suffix never leaks into the manifest key.
    #[test]
    fn base_names_drop_source_suffixes() {
        assert_eq!(base_name("fd (local)"), "fd");
        assert_eq!(base_name("ripgrep"), "ripgrep");
        assert_eq!(base_name("a b c"), "a");
    }

    /// Only a diff with an install, update or removal is applicable.
    #[test]
    fn only_installed_or_missing_entries_are_changes() {
        assert!(!has_changes(&ManifestDiff::default()));
        let in_sync = ManifestDiff {
            in_sync: vec!["fd".into()],
            not_found: vec!["gone".into()],
            ..Default::default()
        };
        assert!(!has_changes(&in_sync));
        let to_install = ManifestDiff {
            to_install: vec![entry("fd")],
            ..Default::default()
        };
        assert!(has_changes(&to_install));
    }

    /// The prune confirmation previews five removals and counts the rest.
    #[test]
    fn prune_confirmation_previews_five_names_and_counts_the_rest() {
        let names: Vec<String> = ["one", "two", "three", "four", "five", "six", "seven"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let action = crate::app::ConfirmAction::ApplyManifest {
            prune: true,
            remove_names: names,
        };
        let message = crate::app::overlays::confirm_message(
            &action,
            crate::core::privilege::PackageMode::System,
        );
        assert_eq!(
            message,
            "Apply manifest with prune? (System) This will remove: one, two, three, four, five and 2 more."
        );
    }

    /// A rename carries its original key so the saved entry replaces the old.
    #[test]
    fn entry_lines_keep_both_the_display_name_and_the_manifest_key() {
        let diff = ManifestDiff {
            in_sync: vec!["fd (local)".to_string()],
            ..Default::default()
        };
        let rows = manifest_entry_lines(&diff);
        let line: &ManifestEntryLine = &rows[0];
        assert_eq!(line.name, "fd (local)");
        assert_eq!(base_name(&line.name), "fd");
    }
}

#[cfg(test)]
/// Tests for the status banner text and error classification.
mod status_tests {
    use super::{ManifestStatus, manifest_status_line};

    /// A missing manifest names the exact section 6.4 error string.
    #[test]
    fn a_missing_manifest_uses_the_exact_error_string() {
        let line = manifest_status_line(&ManifestStatus::FileMissing);
        assert_eq!(line.text, "Manifest file is missing");
        assert!(line.error);
    }

    /// A parse error keeps the manager's message after the banner prefix.
    #[test]
    fn a_parse_error_keeps_its_reason() {
        let line = manifest_status_line(&ManifestStatus::ParseError("bad TOML".into()));
        assert_eq!(line.text, "Parse error: bad TOML");
        assert!(line.error);
    }

    /// The other statuses stay short and are not errors.
    #[test]
    fn idle_loading_and_loaded_banners_are_not_errors() {
        assert_eq!(manifest_status_line(&ManifestStatus::Idle).text, "Idle");
        assert_eq!(
            manifest_status_line(&ManifestStatus::Loading).text,
            "Loading"
        );
        assert_eq!(
            manifest_status_line(&ManifestStatus::Loaded(Default::default())).text,
            "Loaded"
        );
        assert!(!manifest_status_line(&ManifestStatus::Idle).error);
    }
}
