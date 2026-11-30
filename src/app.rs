//! The application's root: the names it presents to the desktop, the choices
//! that drive its appearance, and the vocabulary shared by its actions.
//!
//! The enums re-exported here were first defined in `theme` and `config` to
//! keep those tasks buildable on their own. They converge here so later app
//! modules refer to one canonical type through this root.

pub mod actions;
mod message;
pub mod state;

use std::path::PathBuf;
use std::time::{Duration, Instant};

pub use crate::config::View;
pub use crate::theme::AppTheme;
pub use actions::{
    active_bin_path, adapters_for, changed_between, held_by, held_keys, list_package_binaries,
    missing_manifest, perform_search, rank_results, readable, register_new, scope_note,
    searchable_adapter_ids, searching_adapters, subsequence_score, toggle_manager, update_outcome,
    version_of, wholesale_outcome,
};
pub use message::{ConfirmAction, RepoInfo, WorkScope};
pub use state::{
    AdapterViewState, AppMessage, AppState, BrowseState, InstalledState, ManagerLimit, Question,
    RegisteredAdapter, RegistryTest, SettingsEdit, SettingsEditScope, SettingsState, UpdatesState,
};

/// The name shown in the window and the title bar.
pub const APP_NAME: &str = "Aeris";

/// What the window calls itself to the compositor. A desktop entry naming the
/// same id is the one a running window belongs to, which is how a launcher
/// knows to show its icon rather than a blank one.
pub const APP_ID: &str = "aeris";

/// The manager aeris ships knowing about.
pub const SOAR_ID: &str = "soar";

/// The version built into this binary, from the package manifest.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

impl std::fmt::Display for AppTheme {
    /// Writes the theme choice as a person would name it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppTheme::System => write!(f, "System"),
            AppTheme::Light => write!(f, "Light"),
            AppTheme::Dark => write!(f, "Dark"),
        }
    }
}

impl std::fmt::Display for View {
    /// Writes the destination's name, naming the adapter page "Adapters".
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            View::Dashboard => write!(f, "Dashboard"),
            View::Browse => write!(f, "Browse"),
            View::Installed => write!(f, "Installed"),
            View::Updates => write!(f, "Updates"),
            View::AdapterInfo => write!(f, "Adapters"),
            View::Manifest => write!(f, "Manifest"),
            View::Settings => write!(f, "Settings"),
        }
    }
}

/// The kind of work an operation record describes.
pub enum OperationType {
    /// Bringing a package onto the machine.
    Install,
    /// Taking a package off the machine.
    Remove,
    /// Bringing one package up to date.
    Update,
    /// Bringing every available package up to date.
    UpdateAll,
}

impl std::fmt::Display for OperationType {
    /// Writes the action in the progressive voice the interface uses.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OperationType::Install => write!(f, "Installing"),
            OperationType::Remove => write!(f, "Removing"),
            OperationType::Update => write!(f, "Updating"),
            OperationType::UpdateAll => write!(f, "Updating all"),
        }
    }
}

/// How far along an operation is, in the words its manager used.
#[derive(Debug, Clone)]
pub enum OperationStatus {
    /// The operation has been accepted but has not reported anything yet.
    Starting,
    /// Bytes downloaded so far, against the total expected.
    Downloading {
        /// The number of bytes received.
        current: u64,
        /// The number of bytes expected, or zero when the manager did not say.
        total: u64,
    },
    /// What the manager says it is doing, in its own words. Shown as it came,
    /// since a manager updating a package does not want its own line dressed
    /// up as an install.
    Working(String),
    /// The operation finished successfully.
    Completed,
    /// The operation finished unsuccessfully, with the reason given.
    Failed(String),
}

impl OperationStatus {
    /// The status spelled out for somewhere with room for it.
    pub fn label(&self) -> String {
        match self {
            OperationStatus::Starting => "Starting...".into(),
            OperationStatus::Downloading { current, total } => {
                if *total > 0 {
                    let pct = (*current as f64 / *total as f64 * 100.0) as u64;
                    let current_mb = *current as f64 / 1_048_576.0;
                    let total_mb = *total as f64 / 1_048_576.0;
                    format!("Downloading {pct}% ({current_mb:.1} / {total_mb:.1} MB)")
                } else {
                    "Downloading...".into()
                }
            }
            OperationStatus::Working(phase) => phase.clone(),
            OperationStatus::Completed => "Completed".into(),
            OperationStatus::Failed(e) => format!("Failed: {e}"),
        }
    }

    /// Whether the work this describes is over, one way or the other.
    ///
    /// A record left behind by a finished operation says nothing about what
    /// is happening now, and reading it as though it did leaves the last
    /// thing that happened on screen forever.
    pub fn is_finished(&self) -> bool {
        matches!(
            self,
            OperationStatus::Completed | OperationStatus::Failed(_)
        )
    }

    /// The same thing said in as few characters as it takes, for somewhere
    /// too narrow to spell it out.
    pub fn short_label(&self) -> String {
        match self {
            OperationStatus::Downloading { current, total } if *total > 0 => {
                let percent = (*current as f64 / *total as f64 * 100.0) as u64;
                format!("Downloading {percent}%")
            }
            OperationStatus::Failed(_) => "Failed".into(),
            other => other.label(),
        }
    }

    /// The completed fraction of a reported download, when the total is known.
    pub fn progress(&self) -> Option<f32> {
        match self {
            OperationStatus::Downloading { current, total } if *total > 0 => {
                Some(*current as f32 / *total as f32)
            }
            _ => None,
        }
    }
}

/// One package's place in the current work queue.
pub struct ActiveOperation {
    /// What is being done to the package.
    pub operation_type: OperationType,
    /// The name shown to the person watching.
    pub package_name: String,
    /// How far the work has got.
    pub status: OperationStatus,
}

/// How urgently a transient message should be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    /// Something succeeded.
    Success,
    /// Something failed.
    Error,
    /// Something happened that needs no action.
    Info,
}

/// A transient message shown for a short time and then removed.
pub struct Toast {
    /// The identifier used to find and remove this toast.
    pub id: u64,
    /// The severity the message is shown with.
    pub level: ToastLevel,
    /// The words shown to the person.
    pub message: String,
    /// When the toast was created, for working out when it expires.
    pub created_at: Instant,
    /// How long the toast stays on screen.
    pub duration: Duration,
}

/// The choice offered when a package exposes more than one runnable binary.
#[derive(Debug, Clone)]
pub struct RunPicker {
    /// The name of the package the binaries came from.
    pub package_name: String,
    /// Unique key (id@version) used to track running processes per package.
    pub package_key: String,
    /// Absolute paths of executable candidates inside the install dir.
    pub binaries: Vec<PathBuf>,
}

/// A binary the user launched via Run. Tracked so we can offer a Stop button
/// and reap exited processes periodically.
pub struct RunningProcess {
    /// The identifier used to find and stop this process.
    pub id: u64,
    /// The name shown on the Stop button.
    pub label: String,
    /// The child process handle, kept so it can be killed and reaped.
    pub child: std::process::Child,
}

#[cfg(test)]
mod tests {
    //! The exact labels, defaults and payloads the interface relies on.

    use super::*;
    use crate::core::package::Package;
    use crate::core::privilege::PackageMode;

    /// A package with one distinguishing name, for the payload tests.
    fn package() -> Package {
        Package {
            id: "pkg-id".into(),
            name: "pkg-name".into(),
            version: "1.0".into(),
            adapter_id: "adapter-id".into(),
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

    /// Every confirmation variant keeps its exact payload.
    #[test]
    fn every_confirm_action_keeps_its_payload() {
        let pkg = package();
        let actions = [
            ConfirmAction::Install(pkg.clone(), PackageMode::User),
            ConfirmAction::Update(pkg.clone(), PackageMode::System),
            ConfirmAction::UpdateAll(PackageMode::User),
            ConfirmAction::UpdateEverythingIn {
                adapter_id: "soar".into(),
                adapter_name: "Soar".into(),
                mode: PackageMode::System,
            },
            ConfirmAction::BatchInstall { count: 3 },
            ConfirmAction::BatchUpdate { count: 4 },
            ConfirmAction::RemoveInstalled {
                pkg: pkg.clone(),
                unique_key: "soar@pkg-id@1.0".into(),
                mode: PackageMode::User,
            },
            ConfirmAction::BatchRemoveInstalled { count: 5 },
            ConfirmAction::ApplyManifest {
                prune: true,
                remove_names: vec!["one".into(), "two".into()],
            },
            ConfirmAction::RemoveManifestEntry { name: "one".into() },
            ConfirmAction::ImportInstalledManifest,
        ];
        assert_eq!(actions.len(), 11);

        assert!(matches!(
            &actions[0],
            ConfirmAction::Install(p, PackageMode::User) if p.name == "pkg-name"
        ));
        assert!(matches!(
            &actions[1],
            ConfirmAction::Update(p, PackageMode::System) if p.name == "pkg-name"
        ));
        assert!(matches!(
            &actions[2],
            ConfirmAction::UpdateAll(PackageMode::User)
        ));
        assert!(matches!(
            &actions[3],
            ConfirmAction::UpdateEverythingIn {
                adapter_id,
                adapter_name,
                mode: PackageMode::System,
            } if adapter_id == "soar" && adapter_name == "Soar"
        ));
        assert!(matches!(
            &actions[4],
            ConfirmAction::BatchInstall { count: 3 }
        ));
        assert!(matches!(
            &actions[5],
            ConfirmAction::BatchUpdate { count: 4 }
        ));
        assert!(matches!(
            &actions[6],
            ConfirmAction::RemoveInstalled { pkg: p, unique_key, mode: PackageMode::User }
                if p.name == "pkg-name" && unique_key == "soar@pkg-id@1.0"
        ));
        assert!(matches!(
            &actions[7],
            ConfirmAction::BatchRemoveInstalled { count: 5 }
        ));
        assert!(matches!(
            &actions[8],
            ConfirmAction::ApplyManifest { prune: true, remove_names }
                if remove_names == &["one", "two"]
        ));
        assert!(matches!(
            &actions[9],
            ConfirmAction::RemoveManifestEntry { name } if name == "one"
        ));
        assert!(matches!(
            &actions[10],
            ConfirmAction::ImportInstalledManifest
        ));
    }

    /// Every field of RepoInfo is carried and defaults to nothing.
    #[test]
    fn repo_info_carries_seven_fields() {
        let repo = RepoInfo {
            name: "main".into(),
            url: "https://example.invalid/repo".into(),
            enabled: true,
            desktop_integration: true,
            has_pubkey: true,
            signature_verification: true,
            sync_interval: Some("30m".into()),
        };
        assert_eq!(repo.name, "main");
        assert_eq!(repo.url, "https://example.invalid/repo");
        assert!(repo.enabled);
        assert!(repo.desktop_integration);
        assert!(repo.has_pubkey);
        assert!(repo.signature_verification);
        assert_eq!(repo.sync_interval.as_deref(), Some("30m"));

        let empty = RepoInfo::default();
        assert!(empty.name.is_empty());
        assert!(empty.url.is_empty());
        assert!(!empty.enabled);
        assert!(!empty.desktop_integration);
        assert!(!empty.has_pubkey);
        assert!(!empty.signature_verification);
        assert_eq!(empty.sync_interval, None);
    }

    /// The theme names and their default agree with the settings view.
    #[test]
    fn theme_variants_display_and_default() {
        assert_eq!(AppTheme::System.to_string(), "System");
        assert_eq!(AppTheme::Light.to_string(), "Light");
        assert_eq!(AppTheme::Dark.to_string(), "Dark");
        assert_eq!(AppTheme::default(), AppTheme::System);
        assert_eq!(crate::theme::AppTheme::ALL.len(), 3);
    }

    /// The seven destinations display by their interface names and default
    /// to the dashboard, with only four offered at startup.
    #[test]
    fn view_variants_display_and_default() {
        assert_eq!(View::Dashboard.to_string(), "Dashboard");
        assert_eq!(View::Browse.to_string(), "Browse");
        assert_eq!(View::Installed.to_string(), "Installed");
        assert_eq!(View::Updates.to_string(), "Updates");
        assert_eq!(View::AdapterInfo.to_string(), "Adapters");
        assert_eq!(View::Manifest.to_string(), "Manifest");
        assert_eq!(View::Settings.to_string(), "Settings");
        assert_eq!(View::default(), View::Dashboard);
        assert_eq!(
            View::ALL,
            [
                View::Dashboard,
                View::Browse,
                View::Installed,
                View::Updates
            ]
        );
    }

    /// Operation types are named in the progressive voice.
    #[test]
    fn operation_types_display_exactly() {
        assert_eq!(OperationType::Install.to_string(), "Installing");
        assert_eq!(OperationType::Remove.to_string(), "Removing");
        assert_eq!(OperationType::Update.to_string(), "Updating");
        assert_eq!(OperationType::UpdateAll.to_string(), "Updating all");
    }

    /// Every status spells out its label and says when the work is over.
    #[test]
    fn operation_status_labels_and_finished_states() {
        assert_eq!(OperationStatus::Starting.label(), "Starting...");
        assert_eq!(OperationStatus::Starting.short_label(), "Starting...");
        assert!(!OperationStatus::Starting.is_finished());

        let zero = OperationStatus::Downloading {
            current: 0,
            total: 0,
        };
        assert_eq!(zero.label(), "Downloading...");
        assert_eq!(zero.short_label(), "Downloading...");
        assert_eq!(zero.progress(), None);
        assert!(!zero.is_finished());

        let working = OperationStatus::Working("extracting".into());
        assert_eq!(working.label(), "extracting");
        assert_eq!(working.short_label(), "extracting");
        assert_eq!(working.progress(), None);
        assert!(!working.is_finished());

        assert_eq!(OperationStatus::Completed.label(), "Completed");
        assert_eq!(OperationStatus::Completed.short_label(), "Completed");
        assert_eq!(OperationStatus::Completed.progress(), None);
        assert!(OperationStatus::Completed.is_finished());

        let failed = OperationStatus::Failed("nope".into());
        assert_eq!(failed.label(), "Failed: nope");
        assert_eq!(failed.short_label(), "Failed");
        assert_eq!(failed.progress(), None);
        assert!(failed.is_finished());
    }

    /// A reported percentage is rounded down and its fraction is exact.
    #[test]
    fn downloading_reports_percentage_and_fraction() {
        let status = OperationStatus::Downloading {
            current: 82_100_000,
            total: 341_300_000,
        };
        assert_eq!(status.short_label(), "Downloading 24%");
        assert_eq!(status.label(), "Downloading 24% (78.3 / 325.5 MB)");
        assert_eq!(status.progress(), Some(82_100_000.0 / 341_300_000.0));
        assert!(!status.is_finished());
    }

    /// Toast levels and a toast's timing carry their exact values.
    #[test]
    fn toast_values_are_carried() {
        let now = Instant::now();
        let duration = Duration::from_secs(5);
        let toast = Toast {
            id: 7,
            level: ToastLevel::Info,
            message: "hello".into(),
            created_at: now,
            duration,
        };
        assert_eq!(toast.id, 7);
        assert_eq!(toast.level, ToastLevel::Info);
        assert_eq!(toast.message, "hello");
        assert_eq!(toast.created_at, now);
        assert_eq!(toast.duration, Duration::from_secs(5));
        assert_eq!(ToastLevel::Success as u8, 0);
        assert_eq!(ToastLevel::Error as u8, 1);
        assert_eq!(ToastLevel::Info as u8, 2);
    }

    /// The app constants name the binary and the version it was built with.
    #[test]
    fn app_constants_are_exact() {
        assert_eq!(APP_NAME, "Aeris");
        assert_eq!(APP_ID, "aeris");
        assert_eq!(SOAR_ID, "soar");
        assert_eq!(APP_VERSION, env!("CARGO_PKG_VERSION"));
    }
}
