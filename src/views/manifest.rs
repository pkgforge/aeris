//! The declarative manifest data model shared by adapters and the app.
//!
//! The manifest describes which packages should be present. A diff compares
//! that declaration with what is installed, and an apply report records what
//! happened when the diff was enacted. The edit types hold the form state used
//! to add or change one declaration.

use std::collections::HashMap;
use std::path::PathBuf;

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
#[derive(Debug, Clone, Copy, Default)]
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
#[derive(Debug, Clone, Default)]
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
#[derive(Debug, Clone)]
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
#[derive(Clone)]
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
