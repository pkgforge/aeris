//! The application's root: the names it presents to the desktop, the choices
//! that drive its appearance, and the vocabulary shared by its actions.
//!
//! The enums re-exported here were first defined in `theme` and `config` to
//! keep those tasks buildable on their own. They converge here so later app
//! modules refer to one canonical type through this root.

pub mod actions;
mod message;
pub mod overlays;
pub mod shell;
pub mod state;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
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
    AdapterViewState, AppMessage, AppState, BrowseState, EscapeTarget, InstalledState,
    ManagerLimit, OUTPUT_LOG_LINES, Question, RegisteredAdapter, RegistryTest, SettingsEdit,
    SettingsEditScope, SettingsState, TOAST_DURATION, UpdatesState,
};

use smudge::core::channel::UiSender;
use smudge::core::reactive::{Get, Read, RwSignal, Set};

use crate::adapters::command::{CommandAdapter, DESCRIBE_ARGS};
use crate::core::adapter::{Adapter, AdapterError, ProgressEvent, progress_key};
use crate::core::config::ConfigFieldType;
use crate::core::package::{InstalledPackage, Package, failure_among};
use crate::core::privilege::PackageMode;
use crate::core::registry;
use crate::runtime::tokio_spawn;
use crate::views::manifest::{
    ManifestApplyReport, ManifestEditKind, ManifestEditModal, ManifestEntrySnapshot, ManifestStatus,
};

/// A compact, cloneable mirror of one package used by reactive progress views.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PackageLine {
    /// The package name shown in the progress row.
    pub name: String,
    /// The version the manager offers.
    pub version: String,
    /// The manager's description of the package.
    pub description: Option<String>,
    /// The package's licence, when the manager gives one.
    pub license: Option<String>,
    /// Whether the package is installed already.
    pub installed: bool,
    /// Whether a newer version is available.
    pub update_available: bool,
    /// The status label shown beside the name.
    pub status: String,
    /// The id of the manager that offers the package.
    pub adapter_id: String,
    /// The manager's id for the package, used in selection and progress keys.
    pub package_id: String,
    /// The download size in bytes, when the manager reported one.
    pub size: Option<u64>,
    /// Where the package's icon was found, when it was found.
    pub icon_path: Option<String>,
    /// Whether the package is being installed.
    pub installing: bool,
    /// The completed fraction of a reported download, when known.
    pub progress: Option<f32>,
}

/// A compact, cloneable mirror of one available update used by reactive cards.
///
/// The view builds a card per update with the values that do not change, and
/// reads the values that do from the matching signal mirrors. The original
/// [`crate::core::package::Update`] is kept for the confirm messages.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateLine {
    /// The update being offered, for the confirm message and the progress key.
    pub update: crate::core::package::Update,
    /// The manager that owns the package.
    pub adapter_id: String,
    /// The manager's id for the package.
    pub package_id: String,
    /// The package's human-readable name.
    pub name: String,
    /// The version installed now.
    pub current_version: String,
    /// The version the update would install.
    pub new_version: String,
    /// The size of the download, when the manager reported one.
    pub download_size: Option<u64>,
    /// Whether this update closes a security issue.
    pub is_security: bool,
    /// The unique key used to select this entry.
    pub key: String,
    /// The progress key used for status, output and the manager note.
    pub progress_key: String,
    /// Whether the manager can update just this package.
    pub can_update_one: bool,
}

/// A compact, cloneable mirror of one installed entry used by reactive cards.
#[derive(Debug, Clone, PartialEq)]
pub struct InstalledLine {
    /// The unique key distinguishing this install from another of its name.
    pub unique_key: String,
    /// The installed entry, for Run/Update/Remove messages.
    pub installed: crate::core::package::InstalledPackage,
    /// The package name shown on the card.
    pub name: String,
    /// The installed version, when the manager reported one.
    pub version: String,
    /// The manager's description of the package.
    pub description: Option<String>,
    /// The manager that owns the package.
    pub adapter_id: String,
    /// The manager's id for the package, used in progress keys.
    pub package_id: String,
    /// How much space the install takes on disk.
    pub install_size: u64,
    /// Where the package was installed, when the manager said.
    pub install_path: Option<String>,
    /// The profile the package belongs to, when the manager has profiles.
    pub profile: Option<String>,
    /// Whether the package is pinned to its version.
    pub pinned: bool,
    /// Whether the installation is healthy.
    pub is_healthy: bool,
    /// Whether the manager can run packages.
    pub can_run: bool,
    /// Whether a manager can check this package for an update.
    pub show_update: bool,
    /// The status label shown on the card while work is in flight.
    pub status: String,
    /// The completed fraction of a reported download, when known.
    pub progress: Option<f32>,
    /// Whether the entry is currently being removed.
    pub removing: bool,
    /// Whether the entry is currently being updated.
    pub updating: bool,
    /// How many processes of this package are running.
    pub running_count: usize,
    /// Where the package's icon was found, when it was found.
    pub icon_path: Option<String>,
}

/// A compact, cloneable snapshot of the active operation's label.
#[derive(Debug, Clone, PartialEq)]
pub struct OperationLine {
    /// The verb naming what is being done.
    pub operation: String,
    /// The status of that work.
    pub status: String,
}

/// A compact, cloneable snapshot of one batch's progress.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchLine {
    /// The manager running the batch.
    pub adapter_id: String,
    /// How many packages are done.
    pub completed: u32,
    /// How many packages the batch holds.
    pub total: u32,
    /// How many completed packages failed.
    pub failed: u32,
}

/// A compact, cloneable snapshot of the detail a Browse card shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BrowseDetailLine {
    /// The package's name.
    pub name: String,
    /// Whether the package is installed already.
    pub installed: bool,
    /// Whether the active manager can install it.
    pub can_install: bool,
    /// What the package is built as, when the manager said.
    pub pkg_type: Option<String>,
    /// Where the package is built from, when the manager said.
    pub source: Option<String>,
    /// The version the manager reported for the package.
    pub version: String,
    /// The description when the listing did not carry one.
    pub description: Option<String>,
    /// The home page when the listing did not carry one.
    pub homepage: Option<String>,
    /// The licence when the listing did not carry one.
    pub license: Option<String>,
    /// The download size in bytes.
    pub size: Option<u64>,
    /// The category when the listing did not carry one.
    pub category: Option<String>,
    /// The tags attached to the package.
    pub tags: Vec<String>,
    /// When the package was built, as the manager wrote it.
    pub build_date: Option<String>,
    /// Whatever else the manager reported, labelled as it asked.
    pub extra: Vec<(String, String)>,
}

/// A compact, cloneable snapshot of one transient message.
#[derive(Debug, Clone, PartialEq)]
pub struct ToastLine {
    /// The identifier used to remove this message.
    pub id: u64,
    /// The severity the message is shown with.
    pub level: ToastLevel,
    /// The words shown to the person.
    pub message: String,
}

/// A compact, cloneable snapshot of the question a manager is waiting on.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestionLine {
    /// The manager asking the question.
    pub adapter_id: String,
    /// The package the question is about.
    pub package_id: String,
    /// The question as the manager wrote it.
    pub asked: String,
}

/// A compact, cloneable snapshot of the run picker's offered binaries.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PickerLine {
    /// The name of the package with several binaries.
    pub package_name: String,
    /// The unique key of that package.
    pub package_key: String,
    /// The executable paths offered to the person.
    pub binaries: Vec<PathBuf>,
}

/// A compact, cloneable snapshot of one open settings editor.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SettingsEditLine {
    /// The label shown above the input.
    pub label: String,
    /// The key of the field being edited.
    pub key: String,
    /// The text the editor holds.
    pub input: String,
    /// The kind of control the editor draws.
    pub field_type: ConfigFieldType,
}

/// The signal mirrors the shell and overlays bind to.
///
/// Smudge builds the element tree once. Only a write to one of these signals
/// wakes the bindings that read it, so every value that can change after the
/// build has a mirror here. [`AppState`] remains the source of truth; the
/// channel handler writes both after each message and the cleanup timer
/// writes both after each tick.
#[derive(Clone)]
pub struct UiSignals {
    /// The text typed into the Browse search box.
    pub browse_query: RwSignal<String>,
    /// The destination currently shown.
    pub current_view: RwSignal<View>,
    /// The theme the person chose.
    pub selected_theme: RwSignal<AppTheme>,
    /// Whether the desktop currently reports a dark color scheme.
    pub system_dark: RwSignal<bool>,
    /// The scope currently shown.
    pub current_mode: RwSignal<PackageMode>,
    /// The manager-wide flag that reveals the Manifest destination.
    pub manifest_visible: RwSignal<bool>,
    /// The manager-wide flag that reveals the scope switch.
    pub mode_toggle_visible: RwSignal<bool>,
    /// The label of the work in flight, when there is any.
    pub active_operation: RwSignal<Option<OperationLine>>,
    /// The adapter, counts and failures of the current batch.
    pub batch_progress: RwSignal<Option<BatchLine>>,
    /// The names and statuses shown beside progress rows.
    pub package_progress: RwSignal<Vec<PackageLine>>,
    /// The transient messages waiting to be shown.
    pub toasts: RwSignal<Vec<ToastLine>>,
    /// Whether the toast layer is open.
    pub toasts_open: RwSignal<bool>,
    /// The manager question waiting for an answer.
    pub question: RwSignal<Option<QuestionLine>>,
    /// Whether the question dialog is open.
    pub question_open: RwSignal<bool>,
    /// The action held back for confirmation, as its exact prompt.
    pub confirm_message: RwSignal<Option<String>>,
    /// Whether the confirmation dialog is open.
    pub confirm_open: RwSignal<bool>,
    /// The binaries offered when one package has several.
    pub run_picker: RwSignal<Option<PickerLine>>,
    /// Whether the run picker is open.
    pub run_picker_open: RwSignal<bool>,
    /// The settings editor, when one is open.
    pub settings_edit: RwSignal<Option<SettingsEditLine>>,
    /// Whether the settings editor is open.
    pub settings_edit_open: RwSignal<bool>,
    /// The manifest editor, when one is open.
    pub manifest_edit: RwSignal<Option<ManifestEditModal>>,
    /// Whether the manifest editor is open.
    pub manifest_edit_open: RwSignal<bool>,
    /// The unique keys selected in Browse.
    pub browse_selection: RwSignal<Vec<String>>,
    /// The unique keys selected in Installed.
    pub installed_selection: RwSignal<Vec<String>>,
    /// Whether a Browse package's detail panel is open.
    pub browse_detail_open: RwSignal<bool>,
    /// The packages and counts the shell reports from Browse.
    pub browse_results: RwSignal<Rc<[PackageLine]>>,
    /// The Browse per-card install progress rows.
    pub browse_progress: RwSignal<Vec<PackageLine>>,
    /// The packages and counts the shell reports from Installed.
    pub installed_packages: RwSignal<Rc<[PackageLine]>>,
    /// The installed entries the Installed cards render.
    pub installed_entries: RwSignal<Rc<[InstalledLine]>>,
    /// The updates the shell reports.
    pub updates: RwSignal<Rc<[PackageLine]>>,
    /// The available updates whose cards and selection the Updates view binds.
    pub update_entries: RwSignal<Rc<[UpdateLine]>>,
    /// The keys selected for a batch update.
    pub update_selection: RwSignal<Vec<String>>,
    /// What the managers cannot offer in this view.
    pub update_limits: RwSignal<Vec<ManagerLimit>>,
    /// Why the most recent update check failed, when it did.
    pub update_error: RwSignal<Option<String>>,
    /// The progress key of the work in flight, if any.
    pub updates_updating: RwSignal<Option<String>>,
    /// The last reported status of each package, keyed by progress key.
    pub update_progress: RwSignal<Vec<PackageLine>>,
    /// The scope note for the Updates page, from managers outside the mode.
    pub updates_scope_note: RwSignal<Option<String>>,
    /// The progress keys whose output logs hold at least one line.
    pub output_keys: RwSignal<Vec<String>>,
    /// Whether a search is in flight.
    pub browse_loading: RwSignal<bool>,
    /// Whether an installed load is in flight.
    pub installed_loading: RwSignal<bool>,
    /// Whether the first installed load has completed.
    pub installed_loaded: RwSignal<bool>,
    /// Why the most recent installed load failed, when it did.
    pub installed_error: RwSignal<Option<String>>,
    /// The scope note accounting for managers outside the current mode.
    pub installed_scope_note: RwSignal<Option<String>>,
    /// Whether a repository sync is in flight.
    pub syncing: RwSignal<bool>,
    /// The repositories of each manager, as the Adapters cards show them.
    pub adapter_repos: RwSignal<Vec<(String, Vec<RepoInfo>)>>,
    /// The managers whose repositories are loading, as the Adapters page shows.
    pub adapter_repos_loading: RwSignal<Vec<String>>,
    /// Why a manager's repository load failed, when it did.
    pub adapter_repos_error: RwSignal<Vec<(String, String)>>,
    /// The profiles of each manager, as the Adapters cards show them.
    pub adapter_profiles: RwSignal<Vec<(String, Vec<crate::core::profile::Profile>)>>,
    /// The managers whose profiles are loading, as the Adapters page shows.
    pub adapter_profiles_loading: RwSignal<Vec<String>>,
    /// Why a manager's profile load failed, when it did.
    pub adapter_profiles_error: RwSignal<Vec<(String, String)>>,
    /// The profile being switched to, if any.
    pub switching_profile: RwSignal<Option<String>>,
    /// The repository being synced, when one is in flight.
    pub repo_syncing: RwSignal<Option<String>>,
    /// Why a repository sync failed, when it did.
    pub repo_sync_error: RwSignal<Option<String>>,
    /// The plugins offered by the registries, as the Adapters page shows them.
    pub registry_plugins: RwSignal<Vec<crate::core::registry::PluginEntry>>,
    /// The registry plugins the Available Plugins list offers.
    pub offered_plugins: RwSignal<Vec<OfferedPlugin>>,
    /// Whether a registry listing is in flight.
    pub registry_loading: RwSignal<bool>,
    /// Why the registry listing failed, when it did.
    pub registry_error: RwSignal<Option<String>>,
    /// The number of registries the listing was drawn from.
    pub registry_count: RwSignal<usize>,
    /// The plugin being installed, if any.
    pub installing_plugin: RwSignal<Option<String>>,
    /// The managers with a manifest that cannot be used, and the reasons.
    pub unavailable_adapters: RwSignal<Vec<(crate::core::adapter::AdapterInfo, String)>>,
    /// The registered managers and their enable flags, as the Adapters list shows.
    pub adapter_cards: RwSignal<Vec<(crate::core::adapter::AdapterInfo, bool)>>,
    /// Whether each unusable manager is enabled, keyed by its id.
    pub unusable_enabled: RwSignal<Vec<(String, bool)>>,
    /// Whether an update check is in flight.
    pub updates_loading: RwSignal<bool>,
    /// The text typed into the answer field, shared with the state.
    pub answer_input: RwSignal<String>,
    /// The reason the last manifest apply failed.
    pub manifest_status: RwSignal<String>,
    /// The resolved path of the manifest file, or the default label.
    pub manifest_path: RwSignal<Option<String>>,
    /// Whether applying the diff also removes undeclared packages.
    pub manifest_prune: RwSignal<bool>,
    /// Whether an apply is in flight.
    pub manifest_applying: RwSignal<bool>,
    /// The diff rows the five sections and summary chips render.
    pub manifest_rows: RwSignal<Vec<crate::views::manifest::ManifestEntryLine>>,
    /// Whether the loaded diff has an install, update or removal.
    pub manifest_has_changes: RwSignal<bool>,
    /// The report from the most recent apply.
    pub manifest_last_report: RwSignal<Option<ManifestApplyReport>>,
    /// The reason the most recent apply failed.
    pub manifest_apply_error: RwSignal<Option<String>>,
    /// The reason the most recent manifest save failed.
    pub manifest_save_error: RwSignal<Option<String>>,
    /// The snapshot shown in the detail panel.
    pub manifest_detail: RwSignal<Option<ManifestEntrySnapshot>>,
    /// Whether an update check has completed at least once.
    pub updates_checked: RwSignal<bool>,
    /// How many managers are enabled.
    pub adapter_count: RwSignal<usize>,
    /// How many installed packages reported a problem.
    pub unhealthy_count: RwSignal<usize>,
    /// The package whose Browse detail panel is open.
    pub browse_detail_package: RwSignal<Option<PackageLine>>,
    /// What a Browse card's detail lookup added, when one has answered.
    pub browse_detail: RwSignal<Option<BrowseDetailLine>>,
    /// Why the most recent search failed, when it did.
    pub browse_error: RwSignal<Option<String>>,
    /// Why the most recent install from Browse failed, when it did.
    pub browse_install_error: RwSignal<Option<String>>,
    /// The manager ids the Browse search is narrowed to.
    pub browse_manager_filter: RwSignal<Vec<String>>,
    /// Why the most recent detail lookup failed, when it did.
    pub browse_detail_error: RwSignal<Option<String>>,
    /// Whether a detail lookup is in flight.
    pub browse_detail_loading: RwSignal<bool>,
    /// Whether a search has been run at all in this window.
    pub browse_has_searched: RwSignal<bool>,
    /// The progress key whose output panel is open.
    pub output_open: RwSignal<Option<String>>,
    /// The lines of the currently selected output log.
    pub output_lines: RwSignal<Vec<String>>,
    /// The text currently staged in the settings edit modal.
    pub settings_edit_input: RwSignal<String>,
    /// The startup destination shown in Settings.
    pub settings_startup_view: RwSignal<crate::config::View>,
    /// Whether desktop notifications are wanted, as the Settings switch shows.
    pub settings_notifications: RwSignal<bool>,
    /// The registries and their probes, as the Settings list shows them.
    pub settings_registries: RwSignal<Vec<crate::views::settings::RegistryLine>>,
    /// Whether aeris's own settings differ from what is on disk.
    pub settings_aeris_dirty: RwSignal<bool>,
    /// Why saving aeris's settings failed.
    pub settings_aeris_error: RwSignal<Option<String>>,
    /// Whether the last save of aeris's settings succeeded.
    pub settings_aeris_success: RwSignal<bool>,
    /// Whether a settings save is in flight.
    pub settings_saving: RwSignal<bool>,
    /// The active manager's configuration fields, as the Settings page shows them.
    pub settings_fields: RwSignal<Vec<crate::views::settings::ConfigFieldLine>>,
    /// The active manager's id, when one is driving the app.
    pub settings_adapter_id: RwSignal<Option<String>>,
    /// Whether the adapter's settings differ from what is on disk.
    pub settings_adapter_dirty: RwSignal<bool>,
    /// Why saving the adapter's settings failed.
    pub settings_adapter_error: RwSignal<Option<String>>,
    /// Whether the last save of the adapter's settings succeeded.
    pub settings_adapter_success: RwSignal<bool>,
    /// Last published question-open flag, set by `sync`.
    published_question_open: std::cell::Cell<bool>,
    /// Last published confirm-open flag, set by `sync`.
    published_confirm_open: std::cell::Cell<bool>,
    /// Last published run-picker-open flag, set by `sync`.
    published_run_picker_open: std::cell::Cell<bool>,
    /// Last published settings-edit-open flag, set by `sync`.
    published_settings_edit_open: std::cell::Cell<bool>,
    /// Last published manifest-edit-open flag, set by `sync`.
    published_manifest_edit_open: std::cell::Cell<bool>,
    /// Last settings edit key whose input was published to the signal.
    published_settings_edit_key: std::cell::RefCell<Option<String>>,
}

/// Writes a mirror only when the new value differs from the one it holds.
trait Publish<T> {
    /// Replaces the value and wakes its readers, unless it is unchanged.
    fn publish(&self, value: T);
}

impl<T: PartialEq + 'static> Publish<T> for RwSignal<T> {
    fn publish(&self, value: T) {
        if self.read(|current| current != &value) {
            self.set(value);
        }
    }
}

impl UiSignals {
    /// Creates mirrors from the state the window starts with.
    ///
    /// The signals belong to the build closure's owner, so they live as long
    /// as the window's element tree. Every mirror is written once here so a
    /// binding reads the startup value before the first message arrives.
    pub fn from_state(state: &AppState) -> Self {
        Self {
            browse_query: state.search_input.clone(),
            current_view: RwSignal::new(state.current_view),
            selected_theme: RwSignal::new(state.selected_theme),
            system_dark: RwSignal::new(crate::theme::detect_system_dark_mode()),
            current_mode: RwSignal::new(state.current_mode),
            manifest_visible: RwSignal::new(shell::manifest_visible(state)),
            mode_toggle_visible: RwSignal::new(shell::mode_toggle_visible(state)),
            active_operation: RwSignal::new(operation_line(state)),
            batch_progress: RwSignal::new(batch_line(state)),
            package_progress: RwSignal::new(package_lines(state)),
            toasts: RwSignal::new(toast_lines(state)),
            toasts_open: RwSignal::new(!state.toasts.is_empty()),
            question: RwSignal::new(question_line(state)),
            question_open: RwSignal::new(state.question.is_some()),
            confirm_message: RwSignal::new(confirm_line(state)),
            confirm_open: RwSignal::new(state.confirm_dialog.is_some()),
            run_picker: RwSignal::new(picker_line(state)),
            run_picker_open: RwSignal::new(state.run_picker.is_some()),
            settings_edit: RwSignal::new(settings_line(state)),
            settings_edit_open: RwSignal::new(state.settings_state.edit.is_some()),
            manifest_edit: RwSignal::new(state.manifest_state.edit.clone()),
            manifest_edit_open: RwSignal::new(state.manifest_state.edit.is_some()),
            browse_selection: RwSignal::new(sorted_keys(&state.browse_state.selected)),
            installed_selection: RwSignal::new(sorted_keys(&state.installed_state.selected)),
            browse_detail_open: RwSignal::new(state.browse_state.selected_package.is_some()),
            browse_detail_package: RwSignal::new(state.browse_state.selected_package.as_ref().map(
                |p| PackageLine {
                    name: p.name.clone(),
                    status: p.adapter_id.clone(),
                    ..PackageLine::default()
                },
            )),
            browse_detail: RwSignal::new(browse_detail_line(state)),
            browse_error: RwSignal::new(state.browse_state.error.clone()),
            browse_install_error: RwSignal::new(state.browse_state.install_error.clone()),
            browse_manager_filter: RwSignal::new(sorted_keys(&state.browse_state.manager_filter)),
            browse_detail_error: RwSignal::new(state.browse_state.detail_error.clone()),
            browse_detail_loading: RwSignal::new(state.browse_state.detail_loading),
            browse_has_searched: RwSignal::new(state.browse_state.has_searched),
            browse_results: RwSignal::new(browse_lines(state).into()),
            browse_progress: RwSignal::new(browse_progress_lines(state)),
            installed_packages: RwSignal::new(installed_lines(state).into()),
            installed_entries: RwSignal::new(installed_entry_lines(state).into()),
            updates: RwSignal::new(update_lines(state).into()),
            update_entries: RwSignal::new(update_entry_lines(state).into()),
            update_selection: RwSignal::new(sorted_keys(&state.updates_state.selected)),
            update_limits: RwSignal::new(state.updates_state.limits.clone()),
            update_error: RwSignal::new(state.updates_state.error.clone()),
            updates_updating: RwSignal::new(state.updates_state.updating.clone()),
            update_progress: RwSignal::new(update_progress_lines(state)),
            updates_scope_note: RwSignal::new(installed_scope_note(state)),
            output_keys: RwSignal::new(output_key_lines(state)),
            browse_loading: RwSignal::new(state.browse_state.loading),
            installed_loading: RwSignal::new(state.installed_state.loading),
            installed_loaded: RwSignal::new(state.installed_state.loaded),
            installed_error: RwSignal::new(state.installed_state.error.clone()),
            installed_scope_note: RwSignal::new(installed_scope_note(state)),
            syncing: RwSignal::new(state.adapter_view.syncing.is_some()),
            adapter_repos: RwSignal::new(sorted_map(&state.adapter_view.repos_by_adapter)),
            adapter_repos_loading: RwSignal::new(sorted_keys(
                &state
                    .adapter_view
                    .repos_loading
                    .iter()
                    .filter(|(_, loading)| **loading)
                    .map(|(id, _)| id.clone())
                    .collect(),
            )),
            adapter_repos_error: RwSignal::new(sorted_error_map(&state.adapter_view.repos_error)),
            adapter_profiles: RwSignal::new(sorted_map(&state.adapter_view.profiles_by_adapter)),
            adapter_profiles_loading: RwSignal::new(sorted_keys(
                &state
                    .adapter_view
                    .profiles_loading
                    .iter()
                    .filter(|(_, loading)| **loading)
                    .map(|(id, _)| id.clone())
                    .collect(),
            )),
            adapter_profiles_error: RwSignal::new(sorted_error_map(
                &state.adapter_view.profiles_error,
            )),
            switching_profile: RwSignal::new(state.adapter_view.switching_profile.clone()),
            repo_syncing: RwSignal::new(state.adapter_view.syncing.clone()),
            repo_sync_error: RwSignal::new(state.adapter_view.sync_error.clone()),
            registry_plugins: RwSignal::new(state.adapter_view.registry_plugins.clone()),
            offered_plugins: RwSignal::new(offered_plugins(state)),
            registry_loading: RwSignal::new(state.adapter_view.registry_loading),
            registry_error: RwSignal::new(state.adapter_view.registry_error.clone()),
            registry_count: RwSignal::new(state.adapter_view.registry_count),
            installing_plugin: RwSignal::new(state.adapter_view.installing_plugin.clone()),
            unavailable_adapters: RwSignal::new(state.adapter_view.unavailable.clone()),
            adapter_cards: RwSignal::new(adapter_cards(state)),
            unusable_enabled: RwSignal::new(unusable_enabled(state)),
            updates_loading: RwSignal::new(state.updates_state.loading),
            answer_input: state.answer_input.clone(),
            manifest_status: RwSignal::new(manifest_status_text(&state.manifest_state.status)),
            manifest_path: RwSignal::new(
                state
                    .manifest_state
                    .path
                    .as_ref()
                    .map(|path| path.display().to_string()),
            ),
            manifest_prune: RwSignal::new(state.manifest_state.prune),
            manifest_applying: RwSignal::new(state.manifest_state.applying),
            manifest_rows: RwSignal::new(manifest_rows(&state.manifest_state.status)),
            manifest_has_changes: RwSignal::new(manifest_has_changes(&state.manifest_state.status)),
            manifest_last_report: RwSignal::new(state.manifest_state.last_report),
            manifest_apply_error: RwSignal::new(state.manifest_state.apply_error.clone()),
            manifest_save_error: RwSignal::new(state.manifest_state.save_error.clone()),
            manifest_detail: RwSignal::new(state.manifest_state.selected_snapshot.clone()),
            updates_checked: RwSignal::new(state.updates_state.checked),
            adapter_count: RwSignal::new(state.adapter_manager.enabled_adapters().len()),
            unhealthy_count: RwSignal::new(
                state
                    .installed_state
                    .packages
                    .iter()
                    .filter(|p| !p.is_healthy)
                    .count(),
            ),
            output_open: RwSignal::new(state.open_log.clone()),
            output_lines: RwSignal::new(
                state
                    .open_log
                    .as_deref()
                    .and_then(|key| state.output_log.get(key))
                    .map(|lines| lines.iter().cloned().collect())
                    .unwrap_or_default(),
            ),
            settings_edit_input: RwSignal::new(
                state
                    .settings_state
                    .edit
                    .as_ref()
                    .map(|e| e.input.clone())
                    .unwrap_or_default(),
            ),
            settings_startup_view: RwSignal::new(state.settings_state.startup_view),
            settings_notifications: RwSignal::new(state.settings_state.notifications),
            settings_registries: RwSignal::new(crate::views::settings::registry_lines(state)),
            settings_aeris_dirty: RwSignal::new(state.settings_state.aeris_dirty),
            settings_aeris_error: RwSignal::new(state.settings_state.aeris_save_error.clone()),
            settings_aeris_success: RwSignal::new(state.settings_state.aeris_save_success),
            settings_saving: RwSignal::new(state.settings_state.saving),
            settings_fields: RwSignal::new(crate::views::settings::config_field_lines(state)),
            settings_adapter_id: RwSignal::new(state.adapter.as_ref().map(|a| a.info().id.clone())),
            settings_adapter_dirty: RwSignal::new(state.settings_state.adapter_dirty),
            settings_adapter_error: RwSignal::new(state.settings_state.adapter_save_error.clone()),
            settings_adapter_success: RwSignal::new(state.settings_state.adapter_save_success),
            published_question_open: std::cell::Cell::new(state.question.is_some()),
            published_confirm_open: std::cell::Cell::new(state.confirm_dialog.is_some()),
            published_run_picker_open: std::cell::Cell::new(state.run_picker.is_some()),
            published_settings_edit_open: std::cell::Cell::new(state.settings_state.edit.is_some()),
            published_manifest_edit_open: std::cell::Cell::new(state.manifest_state.edit.is_some()),
            published_settings_edit_key: std::cell::RefCell::new(None),
        }
    }

    /// Writes every mirror from the current state after a message or a tick.
    ///
    /// A mirror is written only when its value changed, and a write wakes
    /// only the bindings that read that mirror, so a tick with nothing new
    /// repaints nothing.
    pub fn sync(&self, state: &AppState) {
        if self
            .browse_query
            .read(|text| text != &state.search_input.get())
        {
            self.browse_query.publish(state.search_input.get());
        }
        self.current_view.publish(state.current_view);
        self.selected_theme.publish(state.selected_theme);
        self.current_mode.publish(state.current_mode);
        self.manifest_visible
            .publish(shell::manifest_visible(state));
        self.mode_toggle_visible
            .publish(shell::mode_toggle_visible(state));
        self.active_operation.publish(operation_line(state));
        self.batch_progress.publish(batch_line(state));
        self.package_progress.publish(package_lines(state));
        self.toasts.publish(toast_lines(state));
        self.toasts_open.publish(!state.toasts.is_empty());
        self.question.publish(question_line(state));
        self.published_question_open.set(state.question.is_some());
        self.question_open.publish(state.question.is_some());
        self.confirm_message.publish(confirm_line(state));
        self.published_confirm_open
            .set(state.confirm_dialog.is_some());
        self.confirm_open.publish(state.confirm_dialog.is_some());
        self.run_picker.publish(picker_line(state));
        self.published_run_picker_open
            .set(state.run_picker.is_some());
        self.run_picker_open.publish(state.run_picker.is_some());
        self.settings_edit.publish(settings_line(state));
        self.published_settings_edit_open
            .set(state.settings_state.edit.is_some());
        self.settings_edit_open
            .publish(state.settings_state.edit.is_some());
        self.manifest_edit
            .publish(state.manifest_state.edit.clone());
        self.published_manifest_edit_open
            .set(state.manifest_state.edit.is_some());
        let edit_key = state
            .settings_state
            .edit
            .as_ref()
            .map(|edit| edit.key.clone());
        if edit_key.is_some() && edit_key != *self.published_settings_edit_key.borrow() {
            self.settings_edit_input.publish(
                state
                    .settings_state
                    .edit
                    .as_ref()
                    .map(|edit| edit.input.clone())
                    .unwrap_or_default(),
            );
            *self.published_settings_edit_key.borrow_mut() = edit_key;
        }
        self.manifest_edit_open
            .publish(state.manifest_state.edit.is_some());
        self.browse_selection
            .publish(sorted_keys(&state.browse_state.selected));
        self.installed_selection
            .publish(sorted_keys(&state.installed_state.selected));
        self.browse_detail_open
            .publish(state.browse_state.selected_package.is_some());
        self.browse_detail_package
            .publish(
                state
                    .browse_state
                    .selected_package
                    .as_ref()
                    .map(|p| PackageLine {
                        name: p.name.clone(),
                        status: p.adapter_id.clone(),
                        ..PackageLine::default()
                    }),
            );
        self.browse_detail.publish(browse_detail_line(state));
        self.browse_error.publish(state.browse_state.error.clone());
        self.browse_install_error
            .publish(state.browse_state.install_error.clone());
        self.browse_manager_filter
            .publish(sorted_keys(&state.browse_state.manager_filter));
        self.browse_detail_error
            .publish(state.browse_state.detail_error.clone());
        self.browse_detail_loading
            .publish(state.browse_state.detail_loading);
        self.browse_has_searched
            .publish(state.browse_state.has_searched);
        self.browse_results.publish(browse_lines(state).into());
        self.browse_progress.publish(browse_progress_lines(state));
        self.installed_packages
            .publish(installed_lines(state).into());
        self.installed_entries
            .publish(installed_entry_lines(state).into());
        self.updates.publish(update_lines(state).into());
        self.update_entries
            .publish(update_entry_lines(state).into());
        self.update_selection
            .publish(sorted_keys(&state.updates_state.selected));
        self.update_limits
            .publish(state.updates_state.limits.clone());
        self.update_error.publish(state.updates_state.error.clone());
        self.updates_updating
            .publish(state.updates_state.updating.clone());
        self.update_progress.publish(update_progress_lines(state));
        self.updates_scope_note.publish(installed_scope_note(state));
        self.output_keys.publish(output_key_lines(state));
        self.browse_loading.publish(state.browse_state.loading);
        self.installed_loading
            .publish(state.installed_state.loading);
        self.installed_loaded.publish(state.installed_state.loaded);
        self.installed_error
            .publish(state.installed_state.error.clone());
        self.installed_scope_note
            .publish(installed_scope_note(state));
        self.syncing.publish(state.adapter_view.syncing.is_some());
        self.adapter_repos
            .publish(sorted_map(&state.adapter_view.repos_by_adapter));
        self.adapter_repos_loading.publish(sorted_keys(
            &state
                .adapter_view
                .repos_loading
                .iter()
                .filter(|(_, loading)| **loading)
                .map(|(id, _)| id.clone())
                .collect(),
        ));
        self.adapter_repos_error
            .publish(sorted_error_map(&state.adapter_view.repos_error));
        self.adapter_profiles
            .publish(sorted_map(&state.adapter_view.profiles_by_adapter));
        self.adapter_profiles_loading.publish(sorted_keys(
            &state
                .adapter_view
                .profiles_loading
                .iter()
                .filter(|(_, loading)| **loading)
                .map(|(id, _)| id.clone())
                .collect(),
        ));
        self.adapter_profiles_error
            .publish(sorted_error_map(&state.adapter_view.profiles_error));
        self.switching_profile
            .publish(state.adapter_view.switching_profile.clone());
        self.repo_syncing
            .publish(state.adapter_view.syncing.clone());
        self.repo_sync_error
            .publish(state.adapter_view.sync_error.clone());
        self.registry_plugins
            .publish(state.adapter_view.registry_plugins.clone());
        self.offered_plugins.publish(offered_plugins(state));
        self.registry_loading
            .publish(state.adapter_view.registry_loading);
        self.registry_error
            .publish(state.adapter_view.registry_error.clone());
        self.registry_count
            .publish(state.adapter_view.registry_count);
        self.installing_plugin
            .publish(state.adapter_view.installing_plugin.clone());
        self.unavailable_adapters
            .publish(state.adapter_view.unavailable.clone());
        self.adapter_cards.publish(adapter_cards(state));
        self.unusable_enabled.publish(unusable_enabled(state));
        self.updates_loading.publish(state.updates_state.loading);
        self.manifest_status
            .publish(manifest_status_text(&state.manifest_state.status));
        self.manifest_path.publish(
            state
                .manifest_state
                .path
                .as_ref()
                .map(|path| path.display().to_string()),
        );
        self.manifest_prune.publish(state.manifest_state.prune);
        self.manifest_applying
            .publish(state.manifest_state.applying);
        self.manifest_rows
            .publish(manifest_rows(&state.manifest_state.status));
        self.manifest_has_changes
            .publish(manifest_has_changes(&state.manifest_state.status));
        self.manifest_last_report
            .publish(state.manifest_state.last_report);
        self.manifest_apply_error
            .publish(state.manifest_state.apply_error.clone());
        self.manifest_save_error
            .publish(state.manifest_state.save_error.clone());
        self.manifest_detail
            .publish(state.manifest_state.selected_snapshot.clone());
        self.updates_checked.publish(state.updates_state.checked);
        self.adapter_count
            .publish(state.adapter_manager.enabled_adapters().len());
        self.unhealthy_count.publish(
            state
                .installed_state
                .packages
                .iter()
                .filter(|p| !p.is_healthy)
                .count(),
        );
        self.output_open.publish(state.open_log.clone());
        self.output_lines.publish(
            state
                .open_log
                .as_deref()
                .and_then(|key| state.output_log.get(key))
                .map(|lines| lines.iter().cloned().collect())
                .unwrap_or_default(),
        );
        self.settings_startup_view
            .publish(state.settings_state.startup_view);
        self.settings_notifications
            .publish(state.settings_state.notifications);
        self.settings_registries
            .publish(crate::views::settings::registry_lines(state));
        self.settings_aeris_dirty
            .publish(state.settings_state.aeris_dirty);
        self.settings_aeris_error
            .publish(state.settings_state.aeris_save_error.clone());
        self.settings_aeris_success
            .publish(state.settings_state.aeris_save_success);
        self.settings_saving.publish(state.settings_state.saving);
        self.settings_fields
            .publish(crate::views::settings::config_field_lines(state));
        self.settings_adapter_id
            .publish(state.adapter.as_ref().map(|a| a.info().id.clone()));
        self.settings_adapter_dirty
            .publish(state.settings_state.adapter_dirty);
        self.settings_adapter_error
            .publish(state.settings_state.adapter_save_error.clone());
        self.settings_adapter_success
            .publish(state.settings_state.adapter_save_success);
    }

    /// Applies the dismissals an overlay made by writing its open flag false.
    ///
    /// Smudge consumes Escape inside an open overlay and writes the overlay's
    /// `open` signal without sending a message. Reconciling here turns that
    /// write into the same message the root key handler would have sent, so
    /// the closed flag survives the next mirror sync. Answers whether any
    /// dismissal was applied.
    pub fn reconcile(&self, state: &mut AppState) -> bool {
        let mut changed = false;
        if state.question.is_some()
            && self.published_question_open.get()
            && !self.question_open.get()
        {
            changed = true;
            apply(
                state,
                AppMessage::QuestionAnswer {
                    answer: String::new(),
                },
            );
        }
        if state.confirm_dialog.is_some()
            && self.published_confirm_open.get()
            && !self.confirm_open.get()
        {
            changed = true;
            apply(state, AppMessage::ConfirmAnswer { accepted: false });
        }
        if state.run_picker.is_some()
            && self.published_run_picker_open.get()
            && !self.run_picker_open.get()
        {
            changed = true;
            apply(
                state,
                AppMessage::DismissEscape {
                    item: EscapeTarget::RunPicker,
                },
            );
        }
        if state.settings_state.edit.is_some()
            && self.published_settings_edit_open.get()
            && !self.settings_edit_open.get()
        {
            changed = true;
            apply(
                state,
                AppMessage::DismissEscape {
                    item: EscapeTarget::SettingsEdit,
                },
            );
        }
        if state.manifest_state.edit.is_some()
            && self.published_manifest_edit_open.get()
            && !self.manifest_edit_open.get()
        {
            changed = true;
            apply(
                state,
                AppMessage::DismissEscape {
                    item: EscapeTarget::ManifestEdit,
                },
            );
        }
        changed
    }
}

/// Drains the progress channel and the manifest watcher at the 100 ms cadence.
///
/// Smudge drains the `UiSender` queue itself each frame, but the Tokio
/// progress channel and the watcher's standard channel are owned by the
/// application and need this pump. Every progress event is applied through
/// the same message pump as a worker result, and a watcher notification is
/// handed to the coalescing reload handler.
///
/// Answers whether anything was drained, so the caller can skip the mirror
/// sync on a quiet tick.
pub fn drain_sources(state: &mut AppState) -> bool {
    let events: Vec<ProgressEvent> = match state.progress_receiver.as_mut() {
        Some(receiver) => {
            let mut events = Vec::new();
            while let Ok(event) = receiver.try_recv() {
                events.push(event);
            }
            events
        }
        None => Vec::new(),
    };
    let mut changed = !events.is_empty();
    for event in events {
        apply(state, AppMessage::Progress(event));
    }
    changed |= actions::process_manifest_watch(state);

    let desktop = state
        .desktop_rx
        .as_ref()
        .and_then(|receiver| receiver.try_recv().ok());
    if let Some(desktop) = desktop {
        state.desktop = Arc::new(desktop);
        changed = true;
    }

    let mut catalog = None;
    if let Some(receiver) = state.icon_catalog_rx.as_ref() {
        while let Ok(loaded) = receiver.try_recv() {
            catalog = Some(loaded);
        }
    }
    if let Some((index, map)) = catalog {
        changed = true;
        if let Some(index) = index {
            state.icon_index = Arc::new(index);
        }
        if let Some(map) = map {
            state.icon_map = Arc::new(map);
        }
        state.icons.clear();
        state.icon_asked.clear();
        state.icon_queue.clear();
        let wanted: Vec<(String, String)> = state
            .browse_state
            .search_results
            .iter()
            .map(|package| (package.adapter_id.clone(), package.name.clone()))
            .chain(state.installed_state.packages.iter().map(|package| {
                (
                    package.package.adapter_id.clone(),
                    package.package.name.clone(),
                )
            }))
            .collect();
        for (adapter_id, name) in wanted {
            crate::views::browse::want_icons_for(
                state,
                std::iter::once((adapter_id.as_str(), name.as_str())),
            );
        }
        crate::views::browse::pump_icon_queue(state);
    }
    changed
}

/// Builds the handler for the UI channel.
///
/// Each message is applied as it arrives, but the mirrors are synced once
/// for all the messages a frame delivers, at the start of the following
/// frame's timers. A burst, such as every visible card asking for its
/// icon, then costs one sync instead of one per message.
pub fn message_handler(
    state: Rc<std::cell::RefCell<AppState>>,
    signals: UiSignals,
) -> impl FnMut(AppMessage) + 'static {
    let sync_pending = Rc::new(std::cell::Cell::new(false));
    move |message| {
        apply(&mut state.borrow_mut(), message);
        if sync_pending.replace(true) {
            return;
        }
        let state = Rc::clone(&state);
        let signals = signals.clone();
        let sync_pending = Rc::clone(&sync_pending);
        smudge::core::timer::after(Duration::ZERO, move || {
            sync_pending.set(false);
            let mut current = state.borrow_mut();
            signals.reconcile(&mut current);
            signals.sync(&current);
        });
    }
}

/// Builds the window's root element from the shared state and its mirrors.
///
/// The state is shared so the channel handler and the cleanup timer can both
/// reach it. Rendering borrows it only to read the fixed configuration; the
/// values that change are read from `signals` inside reactive bindings.
pub fn view_with_signals(
    state: &AppState,
    signals: UiSignals,
) -> impl smudge::core::element::IntoElement + use<> {
    use smudge::prelude::*;

    smudge::core::widget::panel()
        .width(pct(100.0))
        .height(pct(100.0))
        .background(ColorToken("bg"))
        .child(shell::view(state, &signals))
        .child(overlays::view(state, &signals))
        .children(crate::views::titlebar::render_resize_edges())
}

/// The root element for a state whose mirrors can be built on the spot.
///
/// Tests and headless harnesses use this path; the window uses
/// [`view_with_signals`] with mirrors that outlive a single build.
pub fn view(state: &AppState) -> impl smudge::core::element::IntoElement + use<> {
    let signals = UiSignals::from_state(state);
    view_with_signals(state, signals)
}

/// Formats the label the header shows for the work in flight.
fn operation_line(state: &AppState) -> Option<OperationLine> {
    state
        .active_operation
        .as_ref()
        .map(|operation| OperationLine {
            operation: operation.operation_type.to_string(),
            status: operation.status.label(),
        })
}

/// Formats the label the header shows for a batch in flight.
fn batch_line(state: &AppState) -> Option<BatchLine> {
    state
        .batch_progress
        .as_ref()
        .map(|(adapter_id, completed, total, failed)| BatchLine {
            adapter_id: adapter_id.clone(),
            completed: *completed,
            total: *total,
            failed: *failed,
        })
}

/// Copies the Browse card progress rows, keyed by adapter and package id.
fn browse_progress_lines(state: &AppState) -> Vec<PackageLine> {
    let mut lines: Vec<PackageLine> = state
        .browse_state
        .package_progress
        .iter()
        .map(|(key, status)| {
            let (adapter_id, package_id) = match key.split_once(':') {
                Some((adapter, package)) => (adapter.to_string(), package.to_string()),
                None => (String::new(), key.clone()),
            };
            PackageLine {
                name: readable(key),
                status: status.label(),
                adapter_id,
                package_id,
                installing: true,
                ..PackageLine::default()
            }
        })
        .collect();
    lines.sort_by(|left, right| left.name.cmp(&right.name));
    lines
}

/// Copies the progress rows a view card draws into a cloneable form.
fn package_lines(state: &AppState) -> Vec<PackageLine> {
    let mut lines: Vec<PackageLine> = state
        .package_progress
        .iter()
        .map(|(key, status)| PackageLine {
            name: readable(key),
            status: status.label(),
            ..PackageLine::default()
        })
        .collect();
    lines.sort_by(|left, right| left.name.cmp(&right.name));
    lines
}

/// Copies the transient messages into a cloneable form for the toast layer.
fn toast_lines(state: &AppState) -> Vec<ToastLine> {
    state
        .toasts
        .iter()
        .map(|toast| ToastLine {
            id: toast.id,
            level: toast.level,
            message: toast.message.clone(),
        })
        .collect()
}

/// Copies the waiting question into a cloneable form for its dialog.
fn question_line(state: &AppState) -> Option<QuestionLine> {
    state.question.as_ref().map(|question| QuestionLine {
        adapter_id: question.adapter_id.clone(),
        package_id: question.package_id.clone(),
        asked: question.asked.clone(),
    })
}

/// Writes the exact prompt the confirmation dialog shows, when one is open.
fn confirm_line(state: &AppState) -> Option<String> {
    state
        .confirm_dialog
        .as_ref()
        .map(|action| overlays::confirm_message(action, state.current_mode))
}

/// Copies the run picker's data into a cloneable form for its overlay.
fn picker_line(state: &AppState) -> Option<PickerLine> {
    state.run_picker.as_ref().map(|picker| PickerLine {
        package_name: picker.package_name.clone(),
        package_key: picker.package_key.clone(),
        binaries: picker.binaries.clone(),
    })
}

/// Copies the open settings editor into a cloneable form for its modal.
fn settings_line(state: &AppState) -> Option<SettingsEditLine> {
    state
        .settings_state
        .edit
        .as_ref()
        .map(|edit| SettingsEditLine {
            label: edit.label.clone(),
            key: edit.key.clone(),
            input: edit.input.clone(),
            field_type: edit.field_type.clone(),
        })
}

/// Lists selected keys in a stable order so bindings rerun only on a change.
fn sorted_keys(selected: &HashSet<String>) -> Vec<String> {
    let mut keys: Vec<String> = selected.iter().cloned().collect();
    keys.sort();
    keys
}

/// Copies a manager-keyed list into a sorted vector for the Adapters mirrors.
fn sorted_map<V: Clone>(values: &HashMap<String, V>) -> Vec<(String, V)> {
    let mut rows: Vec<(String, V)> = values
        .iter()
        .map(|(id, value)| (id.clone(), value.clone()))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// Copies a manager-keyed error map into a sorted vector for Adapters.
fn sorted_error_map(values: &HashMap<String, String>) -> Vec<(String, String)> {
    sorted_map(values)
}

/// Lists the registered managers and their live enable flags for the Adapters cards.
fn adapter_cards(state: &AppState) -> Vec<(crate::core::adapter::AdapterInfo, bool)> {
    let mut cards = state.adapter_manager.list_adapters_with_status();
    cards.sort_by(|(a, _), (b, _)| b.is_builtin.cmp(&a.is_builtin));
    cards
}

/// A registry plugin as the Available Plugins list offers it.
#[derive(Debug, Clone, PartialEq)]
pub struct OfferedPlugin {
    /// The registry's entry for the plugin.
    pub entry: crate::core::registry::PluginEntry,
    /// The adapter version already on disk, when there is one.
    pub held_version: Option<String>,
    /// The command a plugin kept on disk but not in use still needs.
    pub waiting_for: Option<String>,
    /// Whether the registry offers a newer manifest than the one on disk.
    pub has_update: bool,
}

/// Lists the registry plugins worth offering.
///
/// An adapter already added is offered again only when the registry has a
/// newer manifest. The disk is read here rather than when the listing
/// arrives, so adding or removing a plugin changes its card.
fn offered_plugins(state: &AppState) -> Vec<OfferedPlugin> {
    use crate::core::registry;

    if state.adapter_view.registry_plugins.is_empty() {
        return Vec::new();
    }
    let added: Vec<String> = state
        .adapter_manager
        .list_adapters_with_status()
        .into_iter()
        .map(|(info, _)| info.id)
        .chain(
            state
                .adapter_view
                .unavailable
                .iter()
                .map(|(info, _)| info.id.clone()),
        )
        .collect();
    state
        .adapter_view
        .registry_plugins
        .iter()
        .filter_map(|entry| {
            let is_added = added.contains(&entry.id);
            let has_update = registry::update_for(entry).is_some();
            if is_added && !has_update {
                return None;
            }
            Some(OfferedPlugin {
                entry: entry.clone(),
                held_version: registry::installed_plugin_version(&entry.id),
                waiting_for: (!is_added)
                    .then(|| registry::installed_needs(&entry.id))
                    .flatten(),
                has_update,
            })
        })
        .collect()
}

/// Lists the live enable flags of the unusable managers, keyed by id.
///
/// A manager that cannot run still has a real enable state: a person may have
/// turned it off, which is a choice rather than a missing command. The card
/// reads this mirror so it does not mistake a disabled manager for a broken
/// one, and repaints when the flag changes.
fn unusable_enabled(state: &AppState) -> Vec<(String, bool)> {
    let mut rows: Vec<(String, bool)> = state
        .adapter_view
        .unavailable
        .iter()
        .map(|(info, _)| (info.id.clone(), state.adapter_manager.is_enabled(&info.id)))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// Copies the loaded detail into a cloneable form for the Browse panel.
fn browse_detail_line(state: &AppState) -> Option<BrowseDetailLine> {
    let browse = &state.browse_state;
    let detail = browse.selected_detail.as_ref();
    let package = browse
        .selected_package
        .as_ref()
        .or_else(|| detail.map(|detail| &detail.package))?;
    let can_install = state
        .adapter_manager
        .get_adapter(&package.adapter_id)
        .is_some_and(|adapter| adapter.capabilities().can_install);
    Some(BrowseDetailLine {
        name: package.name.clone(),
        installed: package.installed,
        can_install,
        pkg_type: detail.and_then(|detail| detail.pkg_type.clone()),
        source: detail.and_then(|detail| detail.source.clone()),
        version: if package.version.is_empty() {
            detail
                .map(|detail| detail.package.version.clone())
                .unwrap_or_default()
        } else {
            package.version.clone()
        },
        description: package
            .description
            .clone()
            .or_else(|| detail.and_then(|detail| detail.package.description.clone())),
        homepage: package
            .homepage
            .clone()
            .or_else(|| detail.and_then(|detail| detail.package.homepage.clone())),
        license: package
            .license
            .clone()
            .or_else(|| detail.and_then(|detail| detail.package.license.clone())),
        size: package
            .size
            .or_else(|| detail.and_then(|detail| detail.package.size)),
        category: package
            .category
            .clone()
            .or_else(|| detail.and_then(|detail| detail.package.category.clone())),
        tags: if package.tags.is_empty() {
            detail
                .map(|detail| detail.package.tags.clone())
                .unwrap_or_default()
        } else {
            package.tags.clone()
        },
        build_date: detail.and_then(|detail| detail.build_date.clone()),
        extra: detail
            .map(|detail| detail.extra.clone())
            .unwrap_or_default(),
    })
}

/// Copies browse results into a cloneable form for reactive view cards.
fn browse_lines(state: &AppState) -> Vec<PackageLine> {
    state
        .browse_state
        .search_results
        .iter()
        .map(|package| {
            let icon =
                crate::views::browse::package_icon_path(state, &package.adapter_id, &package.name);
            let progress_key = crate::core::adapter::progress_key(&package.adapter_id, &package.id);
            let installing = state.browse_state.installing.as_deref()
                == Some(progress_key.as_str())
                || state
                    .browse_state
                    .package_progress
                    .get(&progress_key)
                    .is_some_and(|status| !status.is_finished());
            PackageLine {
                name: package.name.clone(),
                version: package.version.clone(),
                description: package.description.clone(),
                license: package.license.clone(),
                installed: package.installed,
                update_available: package.update_available,
                status: if package.installed {
                    "Installed".to_string()
                } else if package.update_available {
                    "Update available".to_string()
                } else {
                    "Available".to_string()
                },
                adapter_id: package.adapter_id.clone(),
                package_id: package.id.clone(),
                size: package.size,
                icon_path: icon,
                installing,
                progress: state
                    .browse_state
                    .package_progress
                    .get(&progress_key)
                    .and_then(|status| status.progress()),
            }
        })
        .collect()
}

/// Copies the installed packages into a cloneable form for reactive cards.
fn installed_lines(state: &AppState) -> Vec<PackageLine> {
    state
        .installed_state
        .packages
        .iter()
        .map(|package| PackageLine {
            name: package.package.name.clone(),
            status: if package.is_healthy {
                "Healthy".to_string()
            } else {
                "Unhealthy".to_string()
            },
            ..PackageLine::default()
        })
        .collect()
}

/// The Installed page's scope note, recomputed whenever the mirrors sync.
fn installed_scope_note(state: &AppState) -> Option<String> {
    let outside = state.adapter_manager.outside_mode(state.current_mode);
    crate::app::scope_note(&outside, state.current_mode)
}

/// Copies the installed entries into the richer form the Installed cards need.
///
/// Every field a card can show is mirrored here so a reason to change one does
/// not have to rebuild the element tree. Work-in-flight flags and progress are
/// resolved against the same progress keys the message pump records under.
fn installed_entry_lines(state: &AppState) -> Vec<InstalledLine> {
    state
        .installed_state
        .packages
        .iter()
        .map(|installed| {
            let unique_key = installed.unique_key();
            let package = &installed.package;
            let progress_key = progress_key(&package.adapter_id, &package.id);
            let status = state.installed_state.package_progress.get(&progress_key);
            let pkey = progress_key.as_str();
            let removing = match state.installed_state.removing.as_deref() {
                Some("__batch__") => state.installed_state.package_progress.contains_key(pkey),
                Some(key) => key == unique_key,
                None => false,
            };
            let updating = state.installed_state.updating.as_deref() == Some(pkey)
                || (state.installed_state.updating.as_deref() == Some("__batch__")
                    && status.is_some());
            let caps = state
                .adapter_manager
                .get_adapter(&package.adapter_id)
                .map(|adapter| *adapter.capabilities())
                .unwrap_or_default();
            let running_count = state
                .running_processes
                .get(&unique_key)
                .map(Vec::len)
                .unwrap_or(0);
            InstalledLine {
                unique_key,
                installed: installed.clone(),
                name: package.name.clone(),
                version: package.version.clone(),
                description: state
                    .desktop
                    .find(&package.name)
                    .and_then(|entry| entry.comment.clone())
                    .or_else(|| package.description.clone()),
                adapter_id: package.adapter_id.clone(),
                package_id: package.id.clone(),
                install_size: installed.install_size,
                install_path: installed.install_path.clone(),
                profile: installed.profile.clone(),
                pinned: installed.pinned,
                is_healthy: installed.is_healthy,
                can_run: caps.can_run,
                show_update: state
                    .installed_state
                    .updatable_adapters
                    .contains(&package.adapter_id),
                status: status.map(|line| line.label()).unwrap_or_default(),
                progress: status.and_then(|line| line.progress()),
                removing,
                updating,
                running_count,
                icon_path: crate::views::browse::package_icon_path(
                    state,
                    &package.adapter_id,
                    &package.name,
                ),
            }
        })
        .collect()
}

/// Writes the manifest status as the short banner text a view can show.
fn manifest_status_text(status: &ManifestStatus) -> String {
    crate::views::manifest::manifest_status_line(status).text
}

/// Copies the loaded diff's rows, or an empty list when nothing was loaded.
fn manifest_rows(status: &ManifestStatus) -> Vec<crate::views::manifest::ManifestEntryLine> {
    match status {
        ManifestStatus::Loaded(diff) => crate::views::manifest::manifest_entry_lines(diff),
        _ => Vec::new(),
    }
}

/// Whether the loaded diff has a change Apply could enact.
fn manifest_has_changes(status: &ManifestStatus) -> bool {
    match status {
        ManifestStatus::Loaded(diff) => crate::views::manifest::has_changes(diff),
        _ => false,
    }
}

/// Copies the available updates into a cloneable form for reactive cards.
fn update_lines(state: &AppState) -> Vec<PackageLine> {
    state
        .updates_state
        .updates
        .iter()
        .map(|update| PackageLine {
            name: update.package.name.clone(),
            status: update.new_version.clone(),
            ..PackageLine::default()
        })
        .collect()
}

/// Copies the available updates into the reactive form the cards render.
///
/// The manager's ability to update one package is fixed for the life of the
/// check, so the card can keep it as a build-time value. Everything that can
/// change while the page stays mounted is read from a mirror instead.
fn update_entry_lines(state: &AppState) -> Vec<UpdateLine> {
    state
        .updates_state
        .updates
        .iter()
        .map(|update| {
            let adapter_id = update.package.adapter_id.clone();
            let package_id = update.package.id.clone();
            let can_update_one = state
                .adapter_manager
                .get_adapter(&adapter_id)
                .is_some_and(|adapter| adapter.capabilities().can_update_one);
            UpdateLine {
                key: crate::core::adapter::package_key(&adapter_id, &package_id),
                progress_key: progress_key(&adapter_id, &package_id),
                update: update.clone(),
                adapter_id,
                package_id,
                name: update.package.name.clone(),
                current_version: update.current_version.clone(),
                new_version: update.new_version.clone(),
                download_size: update.download_size,
                is_security: update.is_security,
                can_update_one,
            }
        })
        .collect()
}

/// Lists the progress keys whose output logs hold at least one line.
///
/// A card learns from this mirror that its own log has output, independently
/// of which log happens to be open at the moment.
fn output_key_lines(state: &AppState) -> Vec<String> {
    let mut keys: Vec<String> = state
        .output_log
        .iter()
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(key, _)| key.clone())
        .collect();
    keys.sort();
    keys
}

/// Copies the statuses of update operations into a cloneable form.
fn update_progress_lines(state: &AppState) -> Vec<PackageLine> {
    state
        .updates_state
        .package_progress
        .iter()
        .map(|(key, status)| PackageLine {
            package_id: key.clone(),
            status: status.label(),
            progress: status.progress(),
            ..PackageLine::default()
        })
        .collect()
}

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

impl AppState {
    /// Builds the application's starting state.
    ///
    /// The order follows startup: read the saved choices, probe soar unless
    /// it was turned off, load and register every manifest without replacing
    /// an id already taken, apply the disabled set, and pick the scope the
    /// enabled managers can actually work in. Each step is recorded in the
    /// state so the views can explain what was found. No adapter call is
    /// awaited here: the probe runs the manager's describe command directly,
    /// while the state is constructed.
    pub fn new() -> Self {
        let aeris_config = crate::config::AerisConfig::load();
        let selected_theme = aeris_config.theme();
        let startup_view = aeris_config.startup_view();
        let mut state = Self::default();

        state.aeris_config = aeris_config;
        state.selected_theme = selected_theme;
        state.current_view = startup_view;

        let mut soar_problem = None;
        let mut adapter = None;
        if !state.aeris_config.is_adapter_disabled(SOAR_ID) {
            match CommandAdapter::from_command(SOAR_ID, DESCRIBE_ARGS)
                .map(CommandAdapter::as_builtin)
            {
                Ok(soar) => {
                    log::info!("Driving soar {}", soar.info().version);
                    state.paths = soar.file_paths().unwrap_or_else(|error| {
                        log::warn!("soar did not say where its files are: {error}");
                        HashMap::new()
                    });
                    let soar: Arc<dyn Adapter> = Arc::new(soar);
                    state.adapter_manager.register(soar.clone());
                    adapter = Some(soar);
                }
                Err(error) => {
                    log::warn!("Soar is unavailable: {error}");
                    soar_problem = Some(match &error {
                        AdapterError::PluginError(said) => said.clone(),
                        other => other.to_string(),
                    });
                }
            }
        }

        for (path, manifest) in crate::adapters::command::manifest::discover() {
            let id = manifest.id.clone();
            match CommandAdapter::new(manifest, Some(path)) {
                Ok(manifest_adapter) => {
                    log::info!("Loaded adapter: {id}");
                    register_new(
                        &mut state.adapter_manager,
                        Arc::new(manifest_adapter) as Arc<dyn Adapter>,
                    );
                }
                Err(error) => {
                    log::warn!("Failed to load adapter {id}: {error}");
                    state
                        .adapter_problems
                        .insert(id, actions::problem_text(&error));
                }
            }
        }

        let disabled: HashSet<String> = state
            .aeris_config
            .disabled_adapters
            .iter()
            .cloned()
            .collect();
        state.adapter_manager.set_disabled(disabled);

        let default_mode = select_default_mode(&state.adapter_manager);
        state.current_mode = default_mode;
        state.selected_install_mode = default_mode;
        state.adapter = adapter;
        state.soar_problem = soar_problem;

        state.settings_state = settings_state(&state);
        state.search_input = RwSignal::new(String::new());
        state.answer_input = RwSignal::new(String::new());
        state.browse_state.search_query = RwSignal::new(String::new());

        let (manifest_watcher_rx, manifest_watcher) =
            spawn_manifest_watcher(state.paths.get("packages_config").map(std::path::Path::new));
        state.manifest_watcher_rx = manifest_watcher_rx;
        state._manifest_watcher = manifest_watcher;

        let (desktop_sender, desktop_receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = desktop_sender.send(crate::core::desktop::Desktop::load());
        });
        state.desktop_rx = Some(desktop_receiver);

        state.icon_index = Arc::new(crate::core::icons::IconIndex::cached());
        state.icon_map = Arc::new(crate::core::icons::IconMap::cached());
        if crate::core::icons::is_stale(crate::core::icons::REFRESH_AFTER)
            || state.icon_index.is_empty()
        {
            let index_source = state
                .aeris_config
                .icon_index_url
                .clone()
                .unwrap_or_else(|| crate::core::icons::DEFAULT_ICON_INDEX_URL.to_string());
            let map_source = state
                .aeris_config
                .icon_map_url
                .clone()
                .unwrap_or_else(|| crate::core::icons::DEFAULT_ICON_MAP_URL.to_string());
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let index = crate::core::icons::refresh_index(&index_source).ok();
                let map = crate::core::icons::refresh_map(&map_source).ok();
                if index.is_some() || map.is_some() {
                    let _ = sender.send((index, map));
                }
            });
            state.icon_catalog_rx = Some(receiver);
        }

        if smudge::core::reactive::Owner::current().is_some() {
            state.ui_sender = Some(smudge::core::channel::channel(move |_message| {}));
        }

        state
    }

    /// Builds a state that sends worker results into the supplied UI channel.
    ///
    /// The build closure of the window owns the channel, so it can hand the
    /// sending half here after creating it. Everything else is built by
    /// [`AppState::new`].
    pub fn with_ui_sender(sender: UiSender<AppMessage>) -> Self {
        let mut state = Self::new();
        state.ui_sender = Some(sender);
        state
    }
}

/// Fills the settings page from the saved choices and the active manager.
fn settings_state(state: &AppState) -> SettingsState {
    let Some(adapter) = state.adapter.as_ref() else {
        return SettingsState::default();
    };
    let schema = adapter.config_schema();
    let mut adapter_settings = HashMap::new();
    if let Some(schema) = &schema {
        for field in &schema.fields {
            if field.aeris_managed
                && let Some(value) = state
                    .aeris_config
                    .get_adapter_setting(&schema.adapter_id, &field.key)
            {
                adapter_settings.insert(field.key.clone(), value.to_string());
            }
        }
    }

    SettingsState {
        selected_theme: state.selected_theme,
        startup_view: state.current_view,
        notifications: state.aeris_config.notifications.unwrap_or(true),
        registries: state.aeris_config.registries(),
        adapter_schema: schema,
        current_config: adapter.initial_config().unwrap_or_default(),
        adapter_settings,
        ..SettingsState::default()
    }
}

/// Chooses the scope the enabled managers can work in.
///
/// A manager that only works system wide has no user packages, so counting
/// its packages under the user's name would be wrong. A manager turned off
/// has no say at all. When nothing supports either scope, user is the
/// starting choice as it is in the source.
fn select_default_mode(manager: &crate::core::adapter_manager::AdapterManager) -> PackageMode {
    let enabled = manager.enabled_adapters();
    if enabled
        .iter()
        .any(|info| info.capabilities.supports_user_packages)
    {
        PackageMode::User
    } else if enabled
        .iter()
        .any(|info| info.capabilities.supports_system_packages)
    {
        PackageMode::System
    } else {
        PackageMode::User
    }
}

/// Switches the scope shown, when an enabled manager can work in the new one.
///
/// A manager turned off does not count, so switching to a scope only it
/// offered would leave the views showing packages nobody can act on. The
/// per-view caches are invalidated so the next render loads the new scope.
fn toggle_mode(state: &mut AppState) {
    let wanted = match state.current_mode {
        PackageMode::User => PackageMode::System,
        PackageMode::System => PackageMode::User,
    };
    let works = state
        .adapter_manager
        .enabled_adapters()
        .iter()
        .any(|info| match wanted {
            PackageMode::User => info.capabilities.supports_user_packages,
            PackageMode::System => info.capabilities.supports_system_packages,
        });
    if !works {
        return;
    }
    state.current_mode = wanted;
    state.installed_state.loaded = false;
    state.installed_state.packages.clear();
    state.updates_state.checked = false;
    state.updates_state.updates.clear();
    state.updates_state.limits.clear();
    if matches!(state.current_view, View::Dashboard | View::Installed) {
        actions::load_installed(state);
    }
    if state.current_view == View::Dashboard {
        check_updates(state);
    }
}

/// Watches the manifest's parent directory for changes to the manifest path.
///
/// The watcher is returned boxed so its concrete `notify` type never appears
/// in the state's fields. A missing path, a directory that cannot be created
/// and a watcher that cannot be installed all leave the state without a
/// watcher rather than stopping startup.
fn spawn_manifest_watcher(
    path: Option<&std::path::Path>,
) -> (
    Option<std::sync::mpsc::Receiver<()>>,
    Option<Box<dyn std::any::Any + Send>>,
) {
    use notify::{EventKind, RecursiveMode, Watcher};

    let Some(path) = path else {
        return (None, None);
    };
    let path = path.to_path_buf();
    let Some(parent) = path.parent().map(std::path::Path::to_path_buf) else {
        return (None, None);
    };
    if let Err(error) = std::fs::create_dir_all(&parent) {
        log::warn!("manifest watcher: cannot create parent dir: {error}");
        return (None, None);
    }

    let (sender, receiver) = std::sync::mpsc::channel();
    let target = path;
    let watcher_result =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                let interesting = matches!(
                    event.kind,
                    EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                );
                if !interesting {
                    return;
                }
                if event.paths.iter().any(|candidate| candidate == &target) {
                    let _ = sender.send(());
                }
            }
            Err(error) => log::warn!("manifest watcher error: {error}"),
        });

    let mut watcher = match watcher_result {
        Ok(watcher) => watcher,
        Err(error) => {
            log::warn!("manifest watcher: failed to create: {error}");
            return (None, None);
        }
    };
    if let Err(error) = watcher.watch(&parent, RecursiveMode::NonRecursive) {
        log::warn!(
            "manifest watcher: failed to watch {}: {error}",
            parent.display()
        );
        return (None, None);
    }

    (
        Some(receiver),
        Some(Box::new(watcher) as Box<dyn std::any::Any + Send>),
    )
}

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

/// Apply one message to the state, without calling an adapter or waiting.
///
/// Every transition a worker reports lands here. Progress events write
/// statuses and output lines; versioned replies are accepted only while they
/// still answer the current request; operation completions clear their flags.
/// Nothing here touches a manager, blocks or awaits: the handlers already
/// did the work and this only records what they said.
///
/// Two outcomes have a single writer to avoid showing the same thing twice.
/// The plugin install's toasts are sent by `install_plugin` as `Toast`
/// messages, so this arm only registers the adapter and clears the in-flight
/// flag. A manifest apply's diff reload belongs to the explicit
/// `ReloadManifest` message sent after `ManifestApplied`, so recording the
/// apply result here does not start a second diff load.
pub fn apply(state: &mut AppState, message: AppMessage) {
    match message {
        AppMessage::ProgressDownload {
            adapter_id,
            package_id,
            current_bytes,
            total_bytes,
        } => {
            let key = crate::core::adapter::progress_key(&adapter_id, &package_id);
            record_progress(
                state,
                key,
                OperationStatus::Downloading {
                    current: current_bytes,
                    total: total_bytes,
                },
            );
        }
        AppMessage::ProgressPhase {
            adapter_id,
            package_id,
            phase,
            ..
        } => {
            let key = crate::core::adapter::progress_key(&adapter_id, &package_id);
            record_progress(state, key, OperationStatus::Working(readable(&phase)));
        }
        AppMessage::ProgressStatus {
            adapter_id,
            package_id,
            message,
        } => {
            let key = crate::core::adapter::progress_key(&adapter_id, &package_id);
            append_output(state, &key, message);
        }
        AppMessage::ProgressAsked {
            adapter_id,
            package_id,
            question,
            answer,
        } => {
            state.answer_input.set(String::new());
            state.question = Some(Question {
                adapter_id,
                package_id,
                asked: question,
                answer,
            });
        }
        AppMessage::ProgressCompleted {
            adapter_id,
            package_id,
        } => {
            let key = crate::core::adapter::progress_key(&adapter_id, &package_id);
            record_progress(state, key, OperationStatus::Completed);
        }
        AppMessage::ProgressFailed {
            adapter_id,
            package_id,
            error,
        } => {
            let key = crate::core::adapter::progress_key(&adapter_id, &package_id);
            record_progress(state, key, OperationStatus::Failed(error));
        }
        AppMessage::ProgressBatch {
            adapter_id,
            completed,
            total,
            failed,
        } => {
            state.batch_progress = if completed >= total && total > 0 {
                None
            } else {
                Some((adapter_id, completed, total, failed))
            };
        }
        AppMessage::Progress(event) => apply_progress(state, event),
        AppMessage::SearchResults {
            version,
            packages,
            error,
        } => {
            if version != state.browse_state.search_debounce_version {
                return;
            }
            state.browse_state.search_results = packages;
            state.browse_state.loading = false;
            state.browse_state.has_searched = true;
            state.browse_state.error = error;
            state.browse_state.result_version += 1;
            state.browse_list = state.browse_state.search_results.clone();
            state.browse_list_version = state.browse_state.result_version;
        }
        AppMessage::InstalledList {
            version,
            packages,
            held,
            updatable_adapters,
            error,
        } => {
            if version != state.installed_state.result_version {
                return;
            }
            state.installed_state.packages = packages;
            state.installed_state.held = held;
            state.installed_state.updatable_adapters = updatable_adapters;
            state.installed_state.loading = false;
            state.installed_state.loaded = true;
            state.installed_state.error = error;
            state.installed_state.result_version += 1;
            state.installed_list = state.installed_state.packages.clone();
            state.installed_list_version = state.installed_state.result_version;
        }
        AppMessage::UpdatesList {
            version,
            updates,
            limits,
            error,
        } => {
            if version != state.updates_state.result_version {
                return;
            }
            state.updates_state.updates = updates;
            state.updates_state.limits = limits;
            state.updates_state.loading = false;
            state.updates_state.checked = true;
            state.updates_state.error = error;
            state.updates_state.result_version += 1;
            state.updates_list = state.updates_state.updates.clone();
            state.updates_list_version = state.updates_state.result_version;
        }
        AppMessage::PackageDetail {
            request_id,
            package,
            detail,
        } => {
            let _ = package;
            if request_id != state.browse_state.detail_request_id {
                return;
            }
            state.browse_state.detail_loading = false;
            match detail {
                Ok(detail) => {
                    state.browse_state.selected_detail = Some(detail);
                    state.browse_state.detail_error = None;
                }
                Err(error) => {
                    state.browse_state.selected_detail = None;
                    state.browse_state.detail_error = Some(error);
                }
            }
            state.browse_state.result_version += 1;
        }
        AppMessage::RegistryResult {
            plugins,
            count,
            error,
            read_at,
        } => {
            state.adapter_view.registry_plugins = plugins;
            state.adapter_view.registry_count = count;
            state.adapter_view.registry_error = error;
            state.adapter_view.registry_read_at = read_at;
            state.adapter_view.registry_loading = false;
        }
        AppMessage::ReposResult {
            adapter_id,
            repos,
            error,
        } => {
            match error {
                Some(error) => {
                    state
                        .adapter_view
                        .repos_error
                        .insert(adapter_id.clone(), error);
                }
                None => {
                    state.adapter_view.repos_error.remove(&adapter_id);
                    state
                        .adapter_view
                        .repos_by_adapter
                        .insert(adapter_id.clone(), repos);
                }
            }
            state
                .adapter_view
                .repos_loading
                .insert(adapter_id.clone(), false);
            state.adapter_view.repos_loaded.insert(adapter_id, true);
            state.adapter_view.repos_version += 1;
        }
        AppMessage::ReposList { repos, error } => {
            state.adapter_view.repos_by_adapter = repos;
            state.adapter_view.registry_error = error;
            state.adapter_view.repos_version += 1;
        }
        AppMessage::ProfilesResult {
            adapter_id,
            profiles,
            error,
        } => {
            match error {
                Some(error) => {
                    state
                        .adapter_view
                        .profiles_error
                        .insert(adapter_id.clone(), error);
                }
                None => {
                    state.adapter_view.profiles_error.remove(&adapter_id);
                    state
                        .adapter_view
                        .profiles_by_adapter
                        .insert(adapter_id.clone(), profiles);
                }
            }
            state
                .adapter_view
                .profiles_loading
                .insert(adapter_id, false);
        }
        AppMessage::ProfilesList { profiles, error } => {
            state.adapter_view.profiles_by_adapter = profiles;
            state.adapter_view.registry_error = error;
        }
        AppMessage::ReposSynced {
            adapter_id,
            repos,
            error,
        } => {
            state.adapter_view.sync_error = error;
            if !repos.is_empty() {
                let summarized: Vec<RepoInfo> = repos
                    .into_iter()
                    .map(|repo| RepoInfo {
                        name: repo.name,
                        url: repo.url,
                        enabled: repo.enabled,
                        desktop_integration: false,
                        has_pubkey: false,
                        signature_verification: false,
                        sync_interval: None,
                    })
                    .collect();
                state
                    .adapter_view
                    .repos_by_adapter
                    .insert(adapter_id, summarized);
            }
        }
        AppMessage::ManifestDiff { diff } => {
            state.manifest_state.status = match diff {
                Ok(diff) => ManifestStatus::Loaded(diff),
                Err(crate::manifest_file::ManifestLoadError::FileMissing) => {
                    ManifestStatus::FileMissing
                }
                Err(crate::manifest_file::ManifestLoadError::Parse(error)) => {
                    ManifestStatus::ParseError(error)
                }
                Err(crate::manifest_file::ManifestLoadError::Other(error)) => {
                    ManifestStatus::Failed(error)
                }
            };
            if let Some(name) = state.manifest_state.selected_entry.clone() {
                match actions::read_manifest_entry(state, &name) {
                    Some(snapshot) => state.manifest_state.selected_snapshot = Some(snapshot),
                    None => {
                        state.manifest_state.selected_entry = None;
                        state.manifest_state.selected_snapshot = None;
                    }
                }
            }
        }
        AppMessage::ManifestApplied { report } => {
            state.manifest_state.applying = false;
            match report {
                Ok(report) => {
                    let finished = format!(
                        "Manifest applied: {} installed, {} updated, {} removed",
                        report.installed, report.updated, report.removed
                    );
                    let (level, message) = if report.failed > 0 {
                        (
                            ToastLevel::Error,
                            format!("{finished}, {} failed", report.failed),
                        )
                    } else {
                        (ToastLevel::Success, finished)
                    };
                    state.manifest_state.last_report = Some(report);
                    state.manifest_state.apply_error = None;
                    add_toast(state, level, message);
                }
                Err(error) => {
                    state.manifest_state.apply_error = Some(error.clone());
                    add_toast(
                        state,
                        ToastLevel::Error,
                        format!("Manifest apply failed: {error}"),
                    );
                }
            }
            state.installed_state.loaded = false;
            state.updates_state.checked = false;
        }
        AppMessage::ManifestEdit { kind, fields } => {
            let name = fields.get("name").cloned().unwrap_or_default();
            let snapshot = ManifestEntrySnapshot {
                name: if name.is_empty() {
                    match &kind {
                        ManifestEditKind::Edit(name) => name.clone(),
                        ManifestEditKind::Add => String::new(),
                    }
                } else {
                    name
                },
                version: fields.get("version").cloned().unwrap_or_default(),
                repo: fields.get("repo").cloned().unwrap_or_default(),
                url: fields.get("url").cloned().unwrap_or_default(),
                github: fields.get("github").cloned().unwrap_or_default(),
                gitlab: fields.get("gitlab").cloned().unwrap_or_default(),
                asset_pattern: fields.get("asset_pattern").cloned().unwrap_or_default(),
                tag_pattern: fields.get("tag_pattern").cloned().unwrap_or_default(),
                include_prerelease: fields.contains_key("include_prerelease"),
                build_commands: fields.get("build_commands").cloned().unwrap_or_default(),
                build_dependencies: fields
                    .get("build_dependencies")
                    .cloned()
                    .unwrap_or_default(),
                install_patterns: fields.get("install_patterns").cloned().unwrap_or_default(),
                profile: fields.get("profile").cloned().unwrap_or_default(),
                pinned: fields.contains_key("pinned"),
                binary_only: fields.contains_key("binary_only"),
            };
            state.manifest_state.edit = Some(ManifestEditModal {
                kind,
                name_input: snapshot.name.clone(),
                version_input: snapshot.version,
                repo_input: snapshot.repo,
                url_input: snapshot.url,
                github_input: snapshot.github,
                gitlab_input: snapshot.gitlab,
                asset_pattern_input: snapshot.asset_pattern,
                tag_pattern_input: snapshot.tag_pattern,
                build_commands_input: snapshot.build_commands,
                build_dependencies_input: snapshot.build_dependencies,
                install_patterns_input: snapshot.install_patterns,
                profile_input: snapshot.profile,
                include_prerelease: snapshot.include_prerelease,
                pinned: snapshot.pinned,
                binary_only: snapshot.binary_only,
            });
            state.manifest_state.pending_edit_focus = true;
        }
        AppMessage::RegistryTestResult { url, result } => {
            let outcome = match result {
                Ok(count) => RegistryTest::Offered(count),
                Err(error) => {
                    let prefix = format!("{url}: ");
                    RegistryTest::Failed(error.strip_prefix(&prefix).unwrap_or(&error).to_string())
                }
            };
            state.settings_state.registry_tests.insert(url, outcome);
        }
        AppMessage::PluginInstalled {
            id,
            name,
            warning,
            error,
            adapter,
        } => {
            let _ = (name, error);
            state.adapter_view.installing_plugin = None;
            if let Some(adapter) = adapter {
                register_new(&mut state.adapter_manager, adapter.0);
            }
            match warning {
                Some(reason) => state.adapter_problems.insert(id, reason),
                None => state.adapter_problems.remove(&id),
            };
            state.adapter_view.unavailable = actions::load_unusable_adapters(state);
        }
        AppMessage::PluginRemoved { name, error } => {
            state.adapter_view.removing_plugin = None;
            state.adapter_view.unavailable = actions::load_unusable_adapters(state);
            match error {
                Some(error) => add_toast(
                    state,
                    ToastLevel::Error,
                    format!("Could not remove {name}: {error}"),
                ),
                None => add_toast(state, ToastLevel::Success, format!("Removed {name}")),
            }
        }
        AppMessage::AerisSettingsSaved { error } => {
            state.settings_state.saving = false;
            match error {
                Some(error) => {
                    state.settings_state.aeris_save_error = Some(error);
                    state.settings_state.aeris_save_success = false;
                }
                None => {
                    state.settings_state.aeris_save_error = None;
                    state.settings_state.aeris_save_success = true;
                    state.settings_state.aeris_dirty = false;
                }
            }
        }
        AppMessage::SettingsSaveFinished => {
            state.settings_state.saving = false;
        }
        AppMessage::WorkFinished { scope } => match scope {
            WorkScope::Registry => state.adapter_view.registry_loading = false,
            WorkScope::Repo(id) => {
                state.adapter_view.repos_loading.insert(id, false);
            }
            WorkScope::Sync => {
                state.adapter_view.syncing = None;
                state.adapter_view.repos_version += 1;
            }
            WorkScope::Profile(id) => {
                state.adapter_view.profiles_loading.insert(id, false);
            }
            WorkScope::SwitchProfile => state.adapter_view.switching_profile = None,
            WorkScope::ManifestApply => state.manifest_state.applying = false,
        },
        AppMessage::AdapterSettingsSaved { adapter_id, error } => {
            let _ = adapter_id;
            match error {
                Some(error) => {
                    state.settings_state.adapter_save_error = Some(error);
                    state.settings_state.adapter_save_success = false;
                }
                None => {
                    state.settings_state.adapter_save_error = None;
                    state.settings_state.adapter_save_success = true;
                    state.settings_state.adapter_dirty = false;
                }
            }
        }
        AppMessage::OperationFinished {
            kind,
            key,
            package,
            status,
            toast,
            reload_installed,
        } => {
            match kind {
                actions::OperationKind::Install => state.browse_state.installing = None,
                actions::OperationKind::Remove => state.installed_state.removing = None,
                actions::OperationKind::Update => {
                    state.updates_state.updating = None;
                    state.installed_state.updating = None;
                }
                actions::OperationKind::UpdateEverything => state.updates_state.updating = None,
            }
            if matches!(status, OperationStatus::Completed)
                && matches!(
                    kind,
                    actions::OperationKind::Install | actions::OperationKind::Remove
                )
                && let Some((adapter_id, package_id)) = package
            {
                let installed = matches!(kind, actions::OperationKind::Install);
                actions::mark_installed(state, &adapter_id, &package_id, installed);
            }
            if let OperationStatus::Failed(reason) = &status
                && matches!(kind, actions::OperationKind::Install)
            {
                state.browse_state.install_error = Some(reason.clone());
            }
            actions::clear_progress(state, &key);
            if let Some((level, message)) = toast {
                add_toast(state, level, message);
            }
            match kind {
                actions::OperationKind::Install => state.browse_state.result_version += 1,
                actions::OperationKind::Remove => state.installed_state.result_version += 1,
                actions::OperationKind::Update | actions::OperationKind::UpdateEverything => {
                    state.updates_state.result_version += 1;
                    state.installed_state.result_version += 1;
                }
            }
            if reload_installed {
                actions::load_installed(state);
            }
        }
        AppMessage::RunPaths {
            package_name,
            package_key,
            install_path,
            paths,
        } => actions::apply_run_paths(state, package_name, package_key, install_path, paths),
        AppMessage::Launched { label, error } => match error {
            Some(error) => add_toast(
                state,
                ToastLevel::Error,
                format!("Failed to run {label}: {error}"),
            ),
            None => add_toast(state, ToastLevel::Info, format!("Launched {label}")),
        },
        AppMessage::Toast { level, message } => add_toast(state, level, message),
        AppMessage::RemoveToast { id } => state.toasts.retain(|toast| toast.id != id),
        AppMessage::ConfirmAnswer { accepted } => {
            let action = state.confirm_dialog.take();
            if accepted && let Some(action) = action {
                apply_confirmed(state, action);
            }
        }
        AppMessage::QuestionAnswer { answer } => {
            let question = state.question.take();
            state.answer_input.set(String::new());
            if let Some(question) = question
                && question.answer.send(answer.trim().to_string()).is_err()
            {
                add_toast(
                    state,
                    ToastLevel::Error,
                    "The manager stopped waiting for an answer".into(),
                );
            }
        }
        AppMessage::ApplySettingsEdit { value } => actions::apply_settings_edit(state, value),
        AppMessage::ApplyManifestEdit {
            editing,
            fields,
            include_prerelease,
            pinned,
            binary_only,
        } => {
            let mut inputs = fields.into_iter();
            let modal = ManifestEditModal {
                kind: match editing {
                    Some(name) => ManifestEditKind::Edit(name),
                    None => ManifestEditKind::Add,
                },
                name_input: inputs.next().unwrap_or_default(),
                version_input: inputs.next().unwrap_or_default(),
                repo_input: inputs.next().unwrap_or_default(),
                url_input: inputs.next().unwrap_or_default(),
                github_input: inputs.next().unwrap_or_default(),
                gitlab_input: inputs.next().unwrap_or_default(),
                asset_pattern_input: inputs.next().unwrap_or_default(),
                tag_pattern_input: inputs.next().unwrap_or_default(),
                build_commands_input: inputs.next().unwrap_or_default(),
                build_dependencies_input: inputs.next().unwrap_or_default(),
                install_patterns_input: inputs.next().unwrap_or_default(),
                profile_input: inputs.next().unwrap_or_default(),
                include_prerelease,
                pinned,
                binary_only,
            };
            state.manifest_state.edit = Some(modal);
            actions::apply_manifest_edit(state);
        }
        AppMessage::LaunchBinary { path, package_key } => {
            actions::spawn_binary(state, &path, &package_key);
        }
        AppMessage::SetView { view } => {
            state.current_view = view;
            if matches!(view, View::Dashboard | View::Installed)
                && !state.installed_state.loaded
                && !state.installed_state.loading
            {
                actions::load_installed(state);
            }
            if matches!(view, View::Dashboard | View::Updates)
                && !state.updates_state.checked
                && !state.updates_state.loading
            {
                check_updates(state);
            }
            if view == View::Manifest && matches!(state.manifest_state.status, ManifestStatus::Idle)
            {
                actions::load_manifest_diff(state);
            }
        }
        AppMessage::ToggleOutput { key } => {
            if state.open_log.as_deref() == Some(key.as_str()) {
                state.open_log = None;
            } else {
                state.open_log = Some(key);
            }
        }
        AppMessage::ToggleMode => toggle_mode(state),
        AppMessage::DismissEscape { item } => match item {
            EscapeTarget::SettingsEdit => actions::close_settings_edit(state),
            EscapeTarget::ManifestEdit => actions::close_manifest_edit(state),
            EscapeTarget::RunPicker => state.run_picker = None,
            EscapeTarget::BrowseSelection => state.browse_state.selected.clear(),
            EscapeTarget::InstalledSelection => state.installed_state.selected.clear(),
            EscapeTarget::BrowseDetail => {
                state.browse_state.selected_package = None;
                state.browse_state.selected_detail = None;
            }
        },
        AppMessage::ManifestChanged => {
            actions::process_manifest_watch(state);
        }
        AppMessage::ReloadManifest | AppMessage::ManifestReload => {
            actions::reload_manifest_diff(state)
        }
        AppMessage::ManifestApplyRequest => actions::request_manifest_apply(state),
        AppMessage::ManifestAdd => actions::open_manifest_add(state),
        AppMessage::ManifestEditOpen { name } => actions::open_manifest_edit(state, name),
        AppMessage::ManifestRemoveRequest { name } => {
            state.confirm_dialog = Some(ConfirmAction::RemoveManifestEntry { name });
        }
        AppMessage::ManifestImportRequest => {
            state.confirm_dialog = Some(ConfirmAction::ImportInstalledManifest);
        }
        AppMessage::ManifestImport => actions::import_installed_into_manifest(state),
        AppMessage::CreateEmptyManifest => actions::create_empty_manifest(state),
        AppMessage::SelectManifestEntry { name } => {
            let snapshot = actions::read_manifest_entry(state, &name);
            state.manifest_state.selected_entry = Some(name);
            state.manifest_state.selected_snapshot = snapshot;
        }
        AppMessage::ClearManifestSelection => {
            state.manifest_state.selected_entry = None;
            state.manifest_state.selected_snapshot = None;
        }
        AppMessage::ToggleManifestPrune => {
            state.manifest_state.prune = !state.manifest_state.prune;
        }
        AppMessage::AdapterAvailability {
            adapter_id,
            available,
            reason,
        } => {
            state
                .adapter_manager
                .set_adapter_enabled(&adapter_id, available);
            if !available {
                state.soar_problem = reason;
            }
        }
        AppMessage::SearchEdited { query } => {
            let changed = state.browse_state.search_query.get() != query;
            if state.search_input.get() != query {
                state.search_input.set(query.clone());
            }
            state.browse_state.search_query.set(query);
            if changed {
                let typed = state.browse_state.search_query.get();
                if typed.is_empty() {
                    actions::abandon_search(state);
                } else {
                    actions::perform_search(state);
                }
            }
        }
        AppMessage::SearchAbandoned => {
            state.browse_state.search_query.set(String::new());
            actions::abandon_search(state);
        }
        AppMessage::ToggleBrowseManager { adapter_id } => {
            actions::toggle_search_manager(state, &adapter_id);
        }
        AppMessage::ToggleBrowseSelection { key } => {
            if !state.browse_state.selected.remove(&key) {
                state.browse_state.selected.insert(key);
            }
        }
        AppMessage::ToggleInstalledSelection { key } => {
            if !state.installed_state.selected.remove(&key) {
                state.installed_state.selected.insert(key);
            }
        }
        AppMessage::RunInstalled { package } => actions::run_installed(state, package),
        AppMessage::StopRunning { key } => actions::stop_running(state, &key),
        AppMessage::ConfirmInstalledUpdate { package } => {
            let mode = state.current_mode;
            state.confirm_dialog = Some(ConfirmAction::Update(package, mode));
        }
        AppMessage::ConfirmRemoveInstalled {
            package,
            unique_key,
        } => {
            let mode = state.current_mode;
            state.confirm_dialog = Some(ConfirmAction::RemoveInstalled {
                pkg: package,
                unique_key,
                mode,
            });
        }
        AppMessage::ConfirmInstalledBatchRemove => {
            let count = state.installed_state.selected.len();
            if count > 0 {
                state.confirm_dialog = Some(ConfirmAction::BatchRemoveInstalled { count });
            }
        }
        AppMessage::BrowseDetail { name } => {
            if let Some(package) = state
                .browse_state
                .search_results
                .iter()
                .find(|package| package.name == name)
                .cloned()
            {
                state.browse_state.selected_package = Some(package.clone());
                actions::load_package_detail(state, package);
            }
        }
        AppMessage::BrowseInstall { name } => {
            if let Some(package) = state
                .browse_state
                .search_results
                .iter()
                .find(|package| package.name == name)
                .cloned()
            {
                let mode = state.current_mode;
                state.confirm_dialog = Some(ConfirmAction::Install(package, mode));
            }
        }
        AppMessage::ConfirmBatchInstall { count } => {
            state.confirm_dialog = Some(ConfirmAction::BatchInstall { count });
        }
        AppMessage::DismissInstallError => state.browse_state.install_error = None,
        AppMessage::WantIcons { packages } => {
            crate::views::browse::want_icons_for(
                state,
                packages
                    .iter()
                    .map(|(adapter, name)| (adapter.as_str(), name.as_str())),
            );
        }
        AppMessage::IconFetched {
            application,
            result,
        } => {
            state.icons_in_flight = state.icons_in_flight.saturating_sub(1);
            match result {
                Ok(path) => {
                    state.icons.insert(application, path);
                }
                Err(error) => log::debug!("no icon: {error}"),
            }
            crate::views::browse::pump_icon_queue(state);
        }
        AppMessage::DashboardAutoLoad => {
            if !state.installed_state.loaded && !state.installed_state.loading {
                actions::load_installed(state);
            }
            if !state.updates_state.checked && !state.updates_state.loading {
                check_updates(state);
            }
        }
        AppMessage::RefreshInstalled => actions::load_installed(state),
        AppMessage::CheckUpdates => {
            check_updates(state);
        }
        AppMessage::SyncRepos => actions::sync_all_repos(state),
        AppMessage::ToggleUpdateSelection { key } => {
            if !state.updates_state.selected.remove(&key) {
                state.updates_state.selected.insert(key);
            }
        }
        AppMessage::ClearUpdateSelection => state.updates_state.selected.clear(),
        AppMessage::ConfirmUpdateAll => {
            let mode = state.current_mode;
            state.confirm_dialog = Some(ConfirmAction::UpdateAll(mode));
        }
        AppMessage::ConfirmUpdateEverythingIn {
            adapter_id,
            adapter_name,
        } => {
            let mode = state.current_mode;
            state.confirm_dialog = Some(ConfirmAction::UpdateEverythingIn {
                adapter_id,
                adapter_name,
                mode,
            });
        }
        AppMessage::ConfirmUpdateBatch => {
            let count = state.updates_state.selected.len();
            if count > 0 {
                state.confirm_dialog = Some(ConfirmAction::BatchUpdate { count });
            }
        }
        AppMessage::ConfirmUpdate { update } => {
            let mode = state.current_mode;
            state.confirm_dialog = Some(ConfirmAction::Update(update.package, mode));
        }
        AppMessage::SetTheme { theme } => {
            state.selected_theme = theme;
            state.settings_state.selected_theme = theme;
            state.settings_state.aeris_dirty = true;
        }
        AppMessage::ToggleNotifications => {
            state.settings_state.notifications = !state.settings_state.notifications;
            state.settings_state.aeris_dirty = true;
        }
        AppMessage::AddRegistry => {
            let at = state.settings_state.registries.len();
            state
                .settings_state
                .registries
                .push(registry::Source::Named {
                    name: "new registry".to_string(),
                    url: String::new(),
                });
            state.settings_state.aeris_dirty = true;
            open_registry_edit(state, at, true);
        }
        AppMessage::OpenRegistryEdit { at, url } => open_registry_edit(state, at, url),
        AppMessage::TestRegistry { at } => test_registry(state, at),
        AppMessage::MoveRegistry { at, up } => {
            let to = match up {
                true if at > 0 => at - 1,
                false if at + 1 < state.settings_state.registries.len() => at + 1,
                _ => return,
            };
            state.settings_state.registries.swap(at, to);
            state.settings_state.aeris_dirty = true;
        }
        AppMessage::RemoveRegistry { at } => {
            if at < state.settings_state.registries.len() {
                state.settings_state.registries.remove(at);
                state.settings_state.aeris_dirty = true;
            }
        }
        AppMessage::SaveAerisSettings => actions::save_aeris_settings(state),
        AppMessage::SaveAdapterSettings => actions::save_adapter_settings(state),
        AppMessage::RevertAdapterSettings => {
            state.settings_state.adapter_config =
                state.settings_state.adapter_config_original.clone();
            state.settings_state.adapter_dirty = false;
            state.settings_state.adapter_save_error = None;
            state.settings_state.adapter_save_success = false;
        }
        AppMessage::OpenAdapterEdit { key } => {
            let label = settings_field_label(state, &key);
            let field_type = settings_field_type(state, &key);
            actions::open_settings_edit(state, &key, &label, field_type);
        }
        AppMessage::ToggleAdapterField { key } => actions::toggle_adapter_config(state, &key),
        AppMessage::SelectAdapterValue { key, value } => {
            actions::apply_settings_edit_for(state, &key, value);
        }
        AppMessage::PickPath { key, folder } => {
            let chosen = if folder {
                rfd::FileDialog::new().pick_folder()
            } else {
                rfd::FileDialog::new().pick_file()
            }
            .map(|path| path.to_string_lossy().into_owned());
            if let Some(sender) = &state.ui_sender {
                let _ = sender.send(AppMessage::ApplyPickedPath { key, path: chosen });
            }
        }
        AppMessage::ApplyPickedPath { key, path } => {
            if let Some(path) = path {
                actions::apply_settings_edit_for(state, &key, path);
            }
        }
        AppMessage::EditRegistryByName { url } => {
            if let Some(at) = registry_at(state, &url) {
                open_registry_edit(state, at, false);
            }
        }
        AppMessage::TestRegistryByUrl { url } => {
            if let Some(at) = registry_at(state, &url) {
                test_registry(state, at);
            }
        }
        AppMessage::MoveRegistryByUrl { url, up } => {
            if let Some(at) = registry_at(state, &url) {
                let to = match up {
                    true if at > 0 => at - 1,
                    false if at + 1 < state.settings_state.registries.len() => at + 1,
                    _ => return,
                };
                state.settings_state.registries.swap(at, to);
                state.settings_state.aeris_dirty = true;
            }
        }
        AppMessage::RemoveRegistryByUrl { url } => {
            if let Some(at) = registry_at(state, &url) {
                state.settings_state.registries.remove(at);
                state.settings_state.aeris_dirty = true;
            }
        }
        AppMessage::FillSettingsEdit { value } => {
            if let Some(edit) = state.settings_state.edit.as_mut() {
                edit.input = value;
            }
        }
        AppMessage::PickModalPath { folder } => {
            let chosen = if folder {
                rfd::FileDialog::new().pick_folder()
            } else {
                rfd::FileDialog::new().pick_file()
            }
            .map(|path| path.to_string_lossy().into_owned());
            if let Some(path) = chosen
                && let Some(sender) = &state.ui_sender
            {
                let _ = sender.send(AppMessage::FillSettingsEdit { value: path });
            }
        }
        AppMessage::AdaptersAutoLoad => {
            if !state.adapter_view.registry_considered {
                actions::load_repos(state);
            }
            actions::consider_registry(state);
            state.adapter_view.unavailable = actions::load_unusable_adapters(state);
        }
        AppMessage::LoadProfiles { adapter_id } => actions::load_profiles(state, &adapter_id),
        AppMessage::FetchPlugins => actions::fetch_registry(state),
        AppMessage::ReloadRepos => actions::load_repos(state),
        AppMessage::ToggleAdapterAvailability {
            adapter_id,
            enabled,
        } => {
            state
                .adapter_manager
                .set_adapter_enabled(&adapter_id, enabled);
            state
                .aeris_config
                .set_adapter_disabled(&adapter_id, !enabled);
            if state.aeris_config.save().is_err() {
                add_toast(
                    state,
                    ToastLevel::Error,
                    format!("Could not save the disabled adapters to disk"),
                );
            }
        }
        AppMessage::RemovePlugin { adapter_id } => {
            state.adapter_manager.unregister(&adapter_id);
            match registry::remove_plugin(&adapter_id) {
                Ok(()) => add_toast(
                    state,
                    ToastLevel::Success,
                    format!("Removed plugin {adapter_id}"),
                ),
                Err(error) => add_toast(
                    state,
                    ToastLevel::Error,
                    format!("Failed to remove plugin files: {error}"),
                ),
            }
        }
        AppMessage::ForgetAdapter { adapter_id } => {
            actions::forget_adapter(state, adapter_id);
            state.adapter_view.unavailable = actions::load_unusable_adapters(state);
        }
        AppMessage::RetryAdapter { adapter_id } => {
            actions::retry_adapter(state, adapter_id);
            state.adapter_view.unavailable = actions::load_unusable_adapters(state);
        }
        AppMessage::InstallPlugin { entry } => actions::install_plugin(state, entry),
        AppMessage::ToggleRepoEnabled {
            adapter_id,
            name,
            enabled,
            mode,
        } => actions::toggle_repo_enabled(state, &adapter_id, &name, enabled, mode),
        AppMessage::SyncRepo { adapter_id, name } => actions::sync_repo(state, &adapter_id, &name),
        AppMessage::SwitchProfile {
            adapter_id,
            profile_id,
        } => actions::switch_to_profile(state, &adapter_id, &profile_id),
    }
    expire_toasts(state);
}

/// The label a schema gives a field, for the editor opened from a value cell.
fn settings_field_label(state: &AppState, key: &str) -> String {
    state
        .settings_state
        .adapter_schema
        .as_ref()
        .and_then(|schema| schema.fields.iter().find(|field| field.key == key))
        .map(|field| field.label.clone())
        .unwrap_or_else(|| key.to_string())
}

/// The control a schema declares for a field, for the editor opened from it.
fn settings_field_type(state: &AppState, key: &str) -> ConfigFieldType {
    state
        .settings_state
        .adapter_schema
        .as_ref()
        .and_then(|schema| schema.fields.iter().find(|field| field.key == key))
        .map(|field| field.field_type.clone())
        .unwrap_or_default()
}

/// Finds a registry's position by its URL, the row's stable identity.
fn registry_at(state: &AppState, url: &str) -> Option<usize> {
    state
        .settings_state
        .registries
        .iter()
        .position(|source| source.url() == url)
}

/// Opens the shared editor for a registry's name or address.
///
/// A registry is an aeris-level setting rather than a manager field, so its
/// editor is staged with the registry scope the message pump applies.
fn open_registry_edit(state: &mut AppState, at: usize, url: bool) {
    let Some(source) = state.settings_state.registries.get(at) else {
        return;
    };
    let (initial, label, scope) = if url {
        (
            source.url().to_string(),
            "Registry address",
            SettingsEditScope::RegistryUrl(at),
        )
    } else {
        (
            source.name(),
            "Registry name",
            SettingsEditScope::RegistryName(at),
        )
    };
    state.settings_state.edit = Some(SettingsEdit {
        scope,
        key: "registries".to_string(),
        label: label.to_string(),
        field_type: crate::core::config::ConfigFieldType::Text,
        input: initial,
    });
    state.pending_settings_edit_focus = true;
}

/// Probes one registry and records how many adapters it offers.
///
/// The read runs on the shared runtime. The URL is kept alongside the result
/// so a move or a rename does not strand the outcome on the wrong row.
fn test_registry(state: &mut AppState, at: usize) {
    let Some(source) = state.settings_state.registries.get(at).cloned() else {
        return;
    };
    let url = source.url().to_string();
    state
        .settings_state
        .registry_tests
        .insert(url.clone(), RegistryTest::Running);
    let sender = state.ui_sender.clone();
    tokio_spawn(async move {
        let (offered, errors) = registry::fetch_all(&[source]);
        let result = match errors.first() {
            Some(error) => Err(error
                .strip_prefix(&format!("{url}: "))
                .unwrap_or(error)
                .to_string()),
            None => Ok(offered.len()),
        };
        if let Some(sender) = sender {
            let _ = sender.send(AppMessage::RegistryTestResult { url, result });
        }
    });
}

/// Ask the managers that can list updates for the ones available now.
///
/// The check runs on the shared runtime and reports one versioned result.
/// Managers that cannot list updates still describe what they can do in the
/// limits the Updates view shows, so the dashboard's `checked` flag becomes
/// true once they answer.
fn check_updates(state: &mut AppState) {
    state.updates_state.loading = true;
    state.updates_state.error = None;
    state.updates_state.result_version += 1;
    let version = state.updates_state.result_version;

    let mode = state.current_mode;
    let manager_adapters = actions::adapters_for(state, mode);
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let mut all_updates = Vec::new();
        let mut limits = Vec::new();
        for adapter in &manager_adapters {
            let capabilities = adapter.capabilities();
            if capabilities.can_list_updates
                && let Ok(updates) = adapter.list_updates(mode).await
            {
                all_updates.extend(updates);
            }
            let said = if !capabilities.can_update {
                continue;
            } else if !capabilities.can_list_updates {
                "does not report which packages have updates."
            } else if !capabilities.can_update_one {
                "updates everything it holds in one go."
            } else {
                continue;
            };
            limits.push(ManagerLimit {
                adapter_id: adapter.info().id.clone(),
                adapter_name: adapter.info().name.clone(),
                said: said.to_string(),
                can_update_all: capabilities.can_update_all,
            });
        }
        post(
            &ui_sender,
            AppMessage::UpdatesList {
                version,
                updates: all_updates,
                limits,
                error: None,
            },
        );
    });
}

/// Drop what the render loop no longer needs: children that exited and
/// messages whose five seconds are over.
///
/// The root calls this each render in the source. Keeping it beside `apply`
/// lets the shell and the message pump call the same cleanup without either
/// of them reaching into the state's fields.
///
/// Answers whether a process or a message went away.
pub fn tick(state: &mut AppState) -> bool {
    let reaped = actions::reap_running(state);
    expire_toasts(state) || reaped
}

/// Map a raw progress event, used when a worker did not need a named variant.
fn apply_progress(state: &mut AppState, event: ProgressEvent) {
    match event {
        ProgressEvent::Download {
            adapter_id,
            package_id,
            current_bytes,
            total_bytes,
        } => apply(
            state,
            AppMessage::ProgressDownload {
                adapter_id,
                package_id,
                current_bytes,
                total_bytes,
            },
        ),
        ProgressEvent::Phase {
            adapter_id,
            package_id,
            phase,
            progress_percent,
        } => apply(
            state,
            AppMessage::ProgressPhase {
                adapter_id,
                package_id,
                phase,
                progress_percent,
            },
        ),
        ProgressEvent::Status {
            adapter_id,
            package_id,
            message,
        } => apply(
            state,
            AppMessage::ProgressStatus {
                adapter_id,
                package_id,
                message,
            },
        ),
        ProgressEvent::Asked {
            adapter_id,
            package_id,
            question,
            answer,
        } => apply(
            state,
            AppMessage::ProgressAsked {
                adapter_id,
                package_id,
                question,
                answer,
            },
        ),
        ProgressEvent::Completed {
            adapter_id,
            package_id,
        } => apply(
            state,
            AppMessage::ProgressCompleted {
                adapter_id,
                package_id,
            },
        ),
        ProgressEvent::Failed {
            adapter_id,
            package_id,
            error,
        } => apply(
            state,
            AppMessage::ProgressFailed {
                adapter_id,
                package_id,
                error,
            },
        ),
        ProgressEvent::BatchProgress {
            adapter_id,
            completed,
            total,
            failed,
        } => apply(
            state,
            AppMessage::ProgressBatch {
                adapter_id,
                completed,
                total,
                failed,
            },
        ),
    }
}

/// Run the action a person accepted.
///
/// Single-package and manifest actions go straight to their handlers. The
/// four batch actions are handled as one grouped operation per manager: they set a shared in-flight flag, ask each manager
/// once with all its packages, then report one result for the whole batch.
/// Their completion is delivered back through `AppMessage` so no worker
/// writes the state directly.
fn apply_confirmed(state: &mut AppState, action: ConfirmAction) {
    match action {
        ConfirmAction::Install(package, mode) => actions::install_package(state, package, mode),
        ConfirmAction::Update(package, mode) => actions::update_package(state, package, mode),
        ConfirmAction::UpdateAll(_mode) => update_all(state),
        ConfirmAction::UpdateEverythingIn {
            adapter_id,
            adapter_name,
            mode,
        } => actions::update_everything_in(state, adapter_id, adapter_name, mode),
        ConfirmAction::BatchInstall { .. } => install_selected(state),
        ConfirmAction::BatchUpdate { .. } => update_selected(state),
        ConfirmAction::RemoveInstalled {
            pkg,
            unique_key,
            mode,
        } => actions::remove_installed_package(state, pkg, unique_key, mode),
        ConfirmAction::BatchRemoveInstalled { .. } => remove_selected(state),
        ConfirmAction::ApplyManifest { prune, .. } => actions::apply_manifest(state, prune),
        ConfirmAction::RemoveManifestEntry { name } => actions::remove_manifest_entry(state, name),
        ConfirmAction::ImportInstalledManifest => actions::import_installed_into_manifest(state),
    }
}

/// Put a message on the UI channel, ignoring a channel that has gone away.
fn post(sender: &Option<UiSender<AppMessage>>, message: AppMessage) {
    if let Some(sender) = sender {
        let _ = sender.send(message);
    }
}

/// The managers that can take a grouped batch, in the order they registered.
fn batch_adapters(state: &AppState) -> Vec<std::sync::Arc<dyn Adapter>> {
    state
        .adapter_manager
        .list_adapters()
        .iter()
        .filter_map(|info| state.adapter_manager.get_adapter(&info.id))
        .collect()
}

/// Report a batch's outcome: one success line or one error line per failure,
/// then one completion message per package to clear its progress and flag.
fn report_batch(
    sender: &Option<UiSender<AppMessage>>,
    packages: &[Package],
    errors: Vec<String>,
    success: String,
    kind: actions::OperationKind,
    reload_installed: bool,
) {
    let succeeded = errors.is_empty();
    if succeeded {
        post(
            sender,
            AppMessage::Toast {
                level: ToastLevel::Success,
                message: success,
            },
        );
    } else {
        for error in errors {
            post(
                sender,
                AppMessage::Toast {
                    level: ToastLevel::Error,
                    message: error,
                },
            );
        }
    }
    for (index, package) in packages.iter().enumerate() {
        post(
            sender,
            AppMessage::OperationFinished {
                kind,
                key: progress_key(&package.adapter_id, &package.id),
                package: if succeeded {
                    Some((package.adapter_id.clone(), package.id.clone()))
                } else {
                    None
                },
                status: if succeeded {
                    OperationStatus::Completed
                } else {
                    OperationStatus::Failed(String::new())
                },
                toast: None,
                reload_installed: reload_installed && index == 0,
            },
        );
    }
}

/// Update every package reported as available, in one grouped request to
/// each manager that owns any of them.
fn update_all(state: &mut AppState) {
    if state.updates_state.updates.is_empty() {
        return;
    }
    state.installed_state.loaded = false;
    let packages: Vec<Package> = state
        .updates_state
        .updates
        .iter()
        .map(|update| update.package.clone())
        .collect();
    state.updates_state.updating = Some("__all__".into());

    let mode = state.current_mode;
    let sender = state.ui_sender.clone();
    let progress = state.progress_sender.clone();
    let adapters = batch_adapters(state);
    let limits = state.updates_state.limits.clone();
    let version = state.updates_state.result_version;
    let count = packages.len();

    tokio_spawn(async move {
        let errors = grouped_update(&adapters, &packages, &progress, mode).await;
        post(
            &sender,
            AppMessage::UpdatesList {
                version,
                updates: Vec::new(),
                limits,
                error: None,
            },
        );
        report_batch(
            &sender,
            &packages,
            errors
                .iter()
                .map(|error| format!("Failed to update: {error}"))
                .collect(),
            format!("Updated {count} packages"),
            actions::OperationKind::UpdateEverything,
            false,
        );
    });
}

/// Update the selected updates in one grouped request per manager.
fn update_selected(state: &mut AppState) {
    if state.updates_state.selected.is_empty() {
        return;
    }
    state.installed_state.loaded = false;
    let packages: Vec<Package> = state
        .updates_state
        .selected
        .iter()
        .filter_map(|key| {
            state
                .updates_state
                .updates
                .iter()
                .find(|update| {
                    crate::core::adapter::package_key(
                        &update.package.adapter_id,
                        &update.package.id,
                    ) == *key
                })
                .map(|update| update.package.clone())
        })
        .collect();
    if packages.is_empty() {
        return;
    }
    state.updates_state.updating = Some("__batch__".into());
    state.updates_state.selected.clear();
    for package in &packages {
        record_progress(
            state,
            progress_key(&package.adapter_id, &package.id),
            OperationStatus::Starting,
        );
    }

    let mode = state.current_mode;
    let sender = state.ui_sender.clone();
    let progress = state.progress_sender.clone();
    let adapters = batch_adapters(state);
    let count = packages.len();

    tokio_spawn(async move {
        let errors = grouped_update(&adapters, &packages, &progress, mode).await;
        report_batch(
            &sender,
            &packages,
            errors
                .iter()
                .map(|error| format!("Failed to update: {error}"))
                .collect(),
            format!("Updated {count} packages"),
            actions::OperationKind::Update,
            false,
        );
    });
}

/// Run one grouped update per manager that owns any of the packages.
async fn grouped_update(
    adapters: &[std::sync::Arc<dyn Adapter>],
    packages: &[Package],
    progress: &crate::core::adapter::ProgressSender,
    mode: crate::core::privilege::PackageMode,
) -> Vec<String> {
    let mut by_adapter: std::collections::HashMap<String, Vec<Package>> =
        std::collections::HashMap::new();
    for package in packages {
        by_adapter
            .entry(package.adapter_id.clone())
            .or_default()
            .push(package.clone());
    }
    let mut errors = Vec::new();
    for (adapter_id, group) in by_adapter {
        let Some(adapter) = adapters
            .iter()
            .find(|adapter| adapter.info().id == adapter_id)
        else {
            continue;
        };
        match adapter.update(&group, Some(progress.clone()), mode).await {
            Ok(results) => {
                if let Some(why) = failure_among(&results) {
                    errors.push(why);
                }
            }
            Err(error) => errors.push(error.to_string()),
        }
    }
    errors
}

/// Install the selected search results, skipping those already installed.
fn install_selected(state: &mut AppState) {
    if state.browse_state.selected.is_empty() {
        return;
    }
    state.installed_state.loaded = false;
    let packages: Vec<Package> = state
        .browse_state
        .selected
        .iter()
        .filter_map(|key| {
            state
                .browse_state
                .search_results
                .iter()
                .find(|package| {
                    crate::core::adapter::package_key(&package.adapter_id, &package.id) == *key
                        && !package.installed
                })
                .cloned()
        })
        .collect();
    if packages.is_empty() {
        return;
    }
    state.browse_state.installing = Some("__batch__".into());
    state.browse_state.selected.clear();
    for package in &packages {
        record_progress(
            state,
            progress_key(&package.adapter_id, &package.id),
            OperationStatus::Starting,
        );
    }

    let mode = state.current_mode;
    let sender = state.ui_sender.clone();
    let progress = state.progress_sender.clone();
    let adapters = batch_adapters(state);
    let count = packages.len();

    tokio_spawn(async move {
        let mut by_adapter: std::collections::HashMap<String, Vec<Package>> =
            std::collections::HashMap::new();
        for package in &packages {
            by_adapter
                .entry(package.adapter_id.clone())
                .or_default()
                .push(package.clone());
        }
        let mut errors = Vec::new();
        for (adapter_id, group) in by_adapter {
            let Some(adapter) = adapters
                .iter()
                .find(|adapter| adapter.info().id == adapter_id)
            else {
                continue;
            };
            match adapter.install(&group, Some(progress.clone()), mode).await {
                Ok(results) => {
                    if let Some(why) = failure_among(&results) {
                        errors.push(why);
                    }
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        report_batch(
            &sender,
            &packages,
            if errors.is_empty() {
                Vec::new()
            } else {
                vec![format!("Install failed. {}", errors.join("; "))]
            },
            format!("Installed {count} packages"),
            actions::OperationKind::Install,
            false,
        );
    });
}

/// Remove the selected installed packages in one grouped request per manager.
fn remove_selected(state: &mut AppState) {
    if state.installed_state.selected.is_empty() {
        return;
    }
    let packages: Vec<Package> = state
        .installed_state
        .packages
        .iter()
        .filter(|package| {
            state
                .installed_state
                .selected
                .contains(&package.unique_key())
        })
        .map(|installed| installed.package.clone())
        .collect();
    if packages.is_empty() {
        return;
    }
    state.installed_state.removing = Some("__batch__".into());
    state.installed_state.selected.clear();
    for package in &packages {
        record_progress(
            state,
            progress_key(&package.adapter_id, &package.id),
            OperationStatus::Starting,
        );
    }

    let mode = state.current_mode;
    let sender = state.ui_sender.clone();
    let progress = state.progress_sender.clone();
    let adapters = batch_adapters(state);
    let count = packages.len();

    tokio_spawn(async move {
        let mut by_adapter: std::collections::HashMap<String, Vec<Package>> =
            std::collections::HashMap::new();
        for package in &packages {
            by_adapter
                .entry(package.adapter_id.clone())
                .or_default()
                .push(package.clone());
        }
        let mut errors = Vec::new();
        for (adapter_id, group) in by_adapter {
            let Some(adapter) = adapters
                .iter()
                .find(|adapter| adapter.info().id == adapter_id)
            else {
                continue;
            };
            if let Err(error) = adapter.remove(&group, Some(progress.clone()), mode).await {
                errors.push(error.to_string());
            }
        }
        report_batch(
            &sender,
            &packages,
            errors
                .iter()
                .map(|error| format!("Failed to remove: {error}"))
                .collect(),
            format!("Removed {count} packages"),
            actions::OperationKind::Remove,
            true,
        );
    });
}

/// Remember a status everywhere a view shows the progress of one operation.
fn record_progress(state: &mut AppState, key: String, status: OperationStatus) {
    state
        .browse_state
        .package_progress
        .insert(key.clone(), status.clone());
    state
        .installed_state
        .package_progress
        .insert(key.clone(), status.clone());
    state.updates_state.package_progress.insert(key, status);
}

/// Append one line to an operation's output, keeping the newest 500 lines.
fn append_output(state: &mut AppState, key: &str, line: String) {
    let lines = state.output_log.entry(key.to_string()).or_default();
    if lines.len() == OUTPUT_LOG_LINES {
        lines.pop_front();
    }
    lines.push_back(line);
}

/// Show a message for five seconds by recording when it was created.
fn add_toast(state: &mut AppState, level: ToastLevel, message: String) {
    let id = state.next_toast_id;
    state.next_toast_id += 1;
    state.toasts.push(Toast {
        id,
        level,
        message,
        created_at: std::time::Instant::now(),
        duration: TOAST_DURATION,
    });
}

/// Drop toasts whose five seconds have passed, answering whether any had.
fn expire_toasts(state: &mut AppState) -> bool {
    let before = state.toasts.len();
    state
        .toasts
        .retain(|toast| toast.created_at.elapsed() < toast.duration);
    state.toasts.len() != before
}

/// Reload the manifest diff from an Idle state, as the watchers do.
fn reload_manifest_diff(state: &mut AppState) {
    state.manifest_state.status = ManifestStatus::Idle;
    actions::reload_manifest_diff(state);
}

#[cfg(test)]
mod tests {
    //! The exact labels, defaults and payloads the interface relies on.

    use super::*;
    use crate::core::adapter::AdapterInfo;
    use crate::core::capabilities::Capabilities;
    use crate::core::package::Package;
    use crate::core::privilege::PackageMode;

    /// An in-memory adapter carrying just an identity and its capabilities.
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
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>> {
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
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstallResult>> {
            Ok(Vec::new())
        }
        async fn list_installed(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstalledPackage>> {
            Ok(Vec::new())
        }
        async fn list_updates(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::Update>> {
            Ok(Vec::new())
        }
    }

    /// Builds a stub identity with the requested scopes.
    fn stub_info(id: &str, user: bool, system: bool) -> AdapterInfo {
        let mut capabilities = Capabilities::default();
        capabilities.supports_user_packages = user;
        capabilities.supports_system_packages = system;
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

    /// Startup registers the builtin first and ignores a second id.
    /// The constructor wires config and mode without a running app.
    #[test]
    fn constructor_new_loads_config_and_initializes_state() {
        let state = AppState::new();
        let config = crate::config::AerisConfig::load();
        assert_eq!(state.selected_theme, config.theme());
        assert_eq!(state.current_view, config.startup_view());
        assert_eq!(state.current_mode, state.selected_install_mode);
    }

    fn constructor_registers_builtin_then_manifests_and_ignores_duplicates() {
        let mut manager = crate::core::adapter_manager::AdapterManager::new();
        let builtin: Arc<dyn Adapter> = Arc::new(StubAdapter(stub_info(SOAR_ID, true, false)));
        assert!(register_new(&mut manager, builtin.clone()));
        assert_eq!(manager.list_adapters()[0].id, SOAR_ID);
        assert!(!manager.list_adapters()[0].is_builtin);

        assert!(register_new(
            &mut manager,
            Arc::new(StubAdapter(stub_info("pacstall", false, true)))
        ));
        let ids = manager
            .list_adapters()
            .iter()
            .map(|info| info.id.as_str())
            .collect::<HashSet<_>>();
        assert_eq!(ids, HashSet::from([SOAR_ID, "pacstall"]));

        assert!(!register_new(
            &mut manager,
            Arc::new(StubAdapter(stub_info(SOAR_ID, false, true)))
        ));
        assert_eq!(manager.list_adapters().len(), 2);
        let soar = manager
            .list_adapters()
            .into_iter()
            .find(|info| info.id == SOAR_ID)
            .expect("soar is registered first");
        assert!(!soar.capabilities.supports_system_packages);
    }

    /// The default scope prefers user, then system, then user again.
    #[test]
    fn constructor_selects_default_mode_from_enabled_capabilities() {
        let mut manager = crate::core::adapter_manager::AdapterManager::new();
        assert_eq!(select_default_mode(&manager), PackageMode::User);

        manager.register(Arc::new(StubAdapter(stub_info("apt", false, true))));
        assert_eq!(select_default_mode(&manager), PackageMode::System);

        manager.register(Arc::new(StubAdapter(stub_info("soar", true, false))));
        assert_eq!(select_default_mode(&manager), PackageMode::User);

        let disabled: HashSet<String> = HashSet::from(["soar".to_string()]);
        manager.set_disabled(disabled);
        assert_eq!(select_default_mode(&manager), PackageMode::System);

        manager.set_disabled(HashSet::from(["apt".to_string()]));
        assert_eq!(select_default_mode(&manager), PackageMode::User);
    }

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

    /// A toast lives for five seconds: the constant and the applied record
    /// agree, and an expired toast is dropped on the next message.
    #[test]
    fn a_toast_expires_after_five_seconds() {
        assert_eq!(TOAST_DURATION, Duration::from_secs(5));
        let mut state = AppState::default();
        apply(
            &mut state,
            AppMessage::Toast {
                level: ToastLevel::Info,
                message: "hello".into(),
            },
        );
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(state.toasts[0].duration, TOAST_DURATION);
        state.toasts[0].created_at = Instant::now() - Duration::from_secs(6);
        apply(
            &mut state,
            AppMessage::Toast {
                level: ToastLevel::Info,
                message: "again".into(),
            },
        );
        assert_eq!(state.toasts.len(), 1);
        assert_eq!(state.toasts[0].message, "again");
    }

    /// The output log holds the newest 500 lines, one for each status event.
    #[test]
    fn output_log_is_capped_at_five_hundred_lines() {
        assert_eq!(OUTPUT_LOG_LINES, 500);
        let mut state = AppState::default();
        for i in 0..510 {
            apply(
                &mut state,
                AppMessage::ProgressStatus {
                    adapter_id: "soar".into(),
                    package_id: "pkg".into(),
                    message: format!("line {i}"),
                },
            );
        }
        let lines = &state.output_log["soar:pkg"];
        assert_eq!(lines.len(), 500);
        assert_eq!(lines.front().unwrap(), "line 10");
        assert_eq!(lines.back().unwrap(), "line 509");
    }

    /// Every `AppMessage` variant is applied to a state with observable
    /// effects. This drives each of the 41 variants, including all seven
    /// progress events, all six work scopes and the version guards.
    #[test]
    fn apply_drives_every_transition() {
        use crate::core::adapter::{AdapterError, AdapterInfo, Result as AdapterResult};
        use crate::core::capabilities::Capabilities;
        use crate::core::package::{InstalledPackage, Package, PackageDetail};
        use crate::views::manifest::{ManifestApplyReport, ManifestDiff};
        use std::collections::{HashMap, HashSet};
        use std::sync::Arc;

        fn package() -> Package {
            Package {
                id: "pkg".into(),
                name: "pkg".into(),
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

        fn installed() -> InstalledPackage {
            InstalledPackage {
                package: package(),
                installed_at: "today".into(),
                install_size: 10,
                install_path: None,
                pinned: false,
                auto_installed: false,
                is_healthy: true,
                profile: None,
            }
        }

        struct StubAdapter(AdapterInfo);

        #[async_trait::async_trait]
        impl crate::core::adapter::Adapter for StubAdapter {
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
            ) -> AdapterResult<Vec<Package>> {
                Ok(Vec::new())
            }
            async fn install(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> AdapterResult<Vec<crate::core::package::InstallResult>> {
                Ok(Vec::new())
            }
            async fn remove(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> AdapterResult<()> {
                Ok(())
            }
            async fn update(
                &self,
                _: &[Package],
                _: Option<crate::core::adapter::ProgressSender>,
                _: PackageMode,
            ) -> AdapterResult<Vec<crate::core::package::InstallResult>> {
                Ok(Vec::new())
            }
            async fn list_installed(&self, _: PackageMode) -> AdapterResult<Vec<InstalledPackage>> {
                Ok(Vec::new())
            }
            async fn list_updates(
                &self,
                _: PackageMode,
            ) -> AdapterResult<Vec<crate::core::package::Update>> {
                Ok(Vec::new())
            }
        }

        let mut state = AppState::default();

        apply(
            &mut state,
            AppMessage::ProgressDownload {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                current_bytes: 50,
                total_bytes: 100,
            },
        );
        assert!(matches!(
            state.browse_state.package_progress["soar:pkg"],
            OperationStatus::Downloading {
                current: 50,
                total: 100
            }
        ));
        apply(
            &mut state,
            AppMessage::ProgressPhase {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                phase: "install_package".into(),
                progress_percent: 0.5,
            },
        );
        assert_eq!(
            state.installed_state.package_progress["soar:pkg"].label(),
            "Install package"
        );
        apply(
            &mut state,
            AppMessage::ProgressStatus {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                message: "one line".into(),
            },
        );
        assert_eq!(state.output_log["soar:pkg"].back().unwrap(), "one line");
        let (tx, rx) = std::sync::mpsc::channel();
        apply(
            &mut state,
            AppMessage::ProgressAsked {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                question: "Continue?".into(),
                answer: tx,
            },
        );
        assert_eq!(state.question.as_ref().unwrap().asked, "Continue?");
        apply(
            &mut state,
            AppMessage::ProgressCompleted {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
            },
        );
        assert!(state.updates_state.package_progress["soar:pkg"].is_finished());
        apply(
            &mut state,
            AppMessage::ProgressFailed {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                error: "bad".into(),
            },
        );
        assert_eq!(
            state.browse_state.package_progress["soar:pkg"].label(),
            "Failed: bad"
        );
        apply(
            &mut state,
            AppMessage::ProgressBatch {
                adapter_id: "soar".into(),
                completed: 2,
                total: 3,
                failed: 0,
            },
        );
        assert_eq!(state.batch_progress, Some(("soar".into(), 2, 3, 0)));
        apply(
            &mut state,
            AppMessage::ProgressBatch {
                adapter_id: "soar".into(),
                completed: 3,
                total: 3,
                failed: 0,
            },
        );
        assert_eq!(state.batch_progress, None);
        apply(
            &mut state,
            AppMessage::Progress(ProgressEvent::Download {
                adapter_id: "soar".into(),
                package_id: "other".into(),
                current_bytes: 1,
                total_bytes: 2,
            }),
        );
        assert!(matches!(
            state.browse_state.package_progress["soar:other"],
            OperationStatus::Downloading {
                current: 1,
                total: 2
            }
        ));

        state.browse_state.search_debounce_version = 4;
        apply(
            &mut state,
            AppMessage::SearchResults {
                version: 3,
                packages: vec![package()],
                error: None,
            },
        );
        assert!(state.browse_state.search_results.is_empty());
        apply(
            &mut state,
            AppMessage::SearchResults {
                version: 4,
                packages: vec![package()],
                error: None,
            },
        );
        assert_eq!(state.browse_state.search_results.len(), 1);
        assert!(!state.browse_state.loading);
        assert!(state.browse_state.has_searched);
        assert_eq!(state.browse_state.result_version, 1);
        assert_eq!(state.browse_list.len(), 1);

        state.installed_state.result_version = 2;
        apply(
            &mut state,
            AppMessage::InstalledList {
                version: 1,
                packages: vec![installed()],
                held: HashSet::from(["soar:pkg".into()]),
                updatable_adapters: HashSet::from(["soar".into()]),
                error: None,
            },
        );
        assert!(state.installed_state.packages.is_empty());
        apply(
            &mut state,
            AppMessage::InstalledList {
                version: 2,
                packages: vec![installed()],
                held: HashSet::from(["soar:pkg".into()]),
                updatable_adapters: HashSet::from(["soar".into()]),
                error: None,
            },
        );
        assert_eq!(state.installed_state.packages.len(), 1);
        assert!(state.installed_state.held.contains("soar:pkg"));
        assert!(state.installed_state.updatable_adapters.contains("soar"));
        assert!(state.installed_state.loaded);
        assert_eq!(state.installed_state.result_version, 3);
        assert_eq!(state.installed_list.len(), 1);

        state.updates_state.result_version = 5;
        state.updates_state.loading = true;
        apply(
            &mut state,
            AppMessage::UpdatesList {
                version: 4,
                updates: Vec::new(),
                limits: Vec::new(),
                error: None,
            },
        );
        assert!(state.updates_state.loading);
        apply(
            &mut state,
            AppMessage::UpdatesList {
                version: 5,
                updates: Vec::new(),
                limits: vec![ManagerLimit {
                    adapter_id: "soar".into(),
                    adapter_name: "Soar".into(),
                    said: "no updates".into(),
                    can_update_all: true,
                }],
                error: None,
            },
        );
        assert!(!state.updates_state.loading);
        assert!(state.updates_state.checked);
        assert_eq!(state.updates_state.limits.len(), 1);
        assert_eq!(state.updates_state.result_version, 6);

        state.browse_state.detail_request_id = 7;
        apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 6,
                package: package(),
                detail: Ok(PackageDetail {
                    package: package(),
                    pkg_type: None,
                    source: None,
                    build_date: None,
                    download_url: None,
                    extra: Vec::new(),
                }),
            },
        );
        assert!(state.browse_state.selected_detail.is_none());
        apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 7,
                package: package(),
                detail: Ok(PackageDetail {
                    package: package(),
                    pkg_type: None,
                    source: None,
                    build_date: None,
                    download_url: None,
                    extra: Vec::new(),
                }),
            },
        );
        assert!(state.browse_state.selected_detail.is_some());
        assert!(!state.browse_state.detail_loading);
        apply(
            &mut state,
            AppMessage::PackageDetail {
                request_id: 7,
                package: package(),
                detail: Err("no detail".into()),
            },
        );
        assert_eq!(
            state.browse_state.detail_error.as_deref(),
            Some("no detail")
        );

        state.adapter_view.registry_loading = true;
        apply(
            &mut state,
            AppMessage::RegistryResult {
                plugins: Vec::new(),
                count: 2,
                error: None,
                read_at: Some(std::time::SystemTime::UNIX_EPOCH),
            },
        );
        assert_eq!(state.adapter_view.registry_count, 2);
        assert!(!state.adapter_view.registry_loading);

        apply(
            &mut state,
            AppMessage::ReposResult {
                adapter_id: "soar".into(),
                repos: vec![RepoInfo {
                    name: "main".into(),
                    ..Default::default()
                }],
                error: None,
            },
        );
        assert_eq!(state.adapter_view.repos_by_adapter["soar"].len(), 1);
        assert!(!state.adapter_view.repos_loading["soar"]);
        assert_eq!(state.adapter_view.repos_version, 1);
        apply(
            &mut state,
            AppMessage::ReposResult {
                adapter_id: "soar".into(),
                repos: Vec::new(),
                error: Some("offline".into()),
            },
        );
        assert_eq!(state.adapter_view.repos_error["soar"].as_str(), "offline");
        apply(
            &mut state,
            AppMessage::ReposList {
                repos: HashMap::new(),
                error: None,
            },
        );
        assert!(state.adapter_view.repos_by_adapter.is_empty());

        apply(
            &mut state,
            AppMessage::ProfilesResult {
                adapter_id: "soar".into(),
                profiles: Vec::new(),
                error: None,
            },
        );
        assert!(!state.adapter_view.profiles_loading["soar"]);
        apply(
            &mut state,
            AppMessage::ProfilesResult {
                adapter_id: "soar".into(),
                profiles: Vec::new(),
                error: Some("no profiles".into()),
            },
        );
        assert_eq!(
            state.adapter_view.profiles_error["soar"].as_str(),
            "no profiles"
        );
        apply(
            &mut state,
            AppMessage::ProfilesList {
                profiles: HashMap::new(),
                error: None,
            },
        );
        assert!(state.adapter_view.profiles_by_adapter.is_empty());

        state.adapter_view.syncing = Some("__all__".into());
        apply(
            &mut state,
            AppMessage::ReposSynced {
                adapter_id: "__all__".into(),
                repos: Vec::new(),
                error: None,
            },
        );
        assert!(state.adapter_view.sync_error.is_none());

        apply(
            &mut state,
            AppMessage::ManifestDiff {
                diff: Ok(ManifestDiff::default()),
            },
        );
        assert!(matches!(
            state.manifest_state.status,
            ManifestStatus::Loaded(_)
        ));
        apply(
            &mut state,
            AppMessage::ManifestApplied {
                report: Ok(ManifestApplyReport {
                    installed: 1,
                    updated: 2,
                    removed: 3,
                    failed: 0,
                }),
            },
        );
        assert!(!state.manifest_state.applying);
        assert_eq!(state.manifest_state.last_report.unwrap().installed, 1);
        assert_eq!(
            state.toasts.last().unwrap().message,
            "Manifest applied: 1 installed, 2 updated, 3 removed"
        );
        apply(
            &mut state,
            AppMessage::ManifestApplied {
                report: Err("apply failed".into()),
            },
        );
        assert_eq!(
            state.manifest_state.apply_error.as_deref(),
            Some("apply failed")
        );

        apply(
            &mut state,
            AppMessage::ManifestEdit {
                kind: ManifestEditKind::Add,
                fields: HashMap::from([("name".into(), "demo".into())]),
            },
        );
        assert_eq!(
            state.manifest_state.edit.as_ref().unwrap().name_input,
            "demo"
        );

        apply(
            &mut state,
            AppMessage::RegistryTestResult {
                url: "https://example.invalid/repo".into(),
                result: Ok(3),
            },
        );
        assert!(matches!(
            state.settings_state.registry_tests["https://example.invalid/repo"],
            RegistryTest::Offered(3)
        ));

        let toasts_before_plugin = state.toasts.len();
        state.adapter_view.installing_plugin = Some("demo".into());
        let info = AdapterInfo {
            id: "demo".into(),
            name: "Demo".into(),
            version: "1.0".into(),
            manifest_version: "1".into(),
            capabilities: Capabilities::default(),
            enabled: true,
            is_builtin: false,
            plugin_path: None,
            description: String::new(),
            icon: None,
        };
        apply(
            &mut state,
            AppMessage::PluginInstalled {
                id: "demo".into(),
                name: "demo".into(),
                warning: None,
                error: None,
                adapter: Some(RegisteredAdapter(Arc::new(StubAdapter(info)))),
            },
        );
        assert!(state.adapter_view.installing_plugin.is_none());
        assert!(state.adapter_manager.get_adapter("demo").is_some());
        assert_eq!(state.toasts.len(), toasts_before_plugin);
        apply(
            &mut state,
            AppMessage::PluginInstalled {
                id: "demo".into(),
                name: "demo".into(),
                warning: Some("demo is 1, older than the 2 this needs".into()),
                error: None,
                adapter: None,
            },
        );
        assert_eq!(state.toasts.len(), toasts_before_plugin);
        assert_eq!(
            state.adapter_problems.get("demo").map(String::as_str),
            Some("demo is 1, older than the 2 this needs")
        );
        apply(
            &mut state,
            AppMessage::PluginInstalled {
                id: "demo".into(),
                name: "demo".into(),
                warning: None,
                error: Some("Could not add demo: offline".into()),
                adapter: None,
            },
        );
        assert_eq!(state.toasts.len(), toasts_before_plugin);

        state.adapter_view.removing_plugin = Some("demo".into());
        apply(
            &mut state,
            AppMessage::PluginRemoved {
                name: "demo".into(),
                error: None,
            },
        );
        assert!(state.adapter_view.removing_plugin.is_none());
        assert_eq!(state.toasts.last().unwrap().message, "Removed demo");

        state.settings_state.saving = true;
        apply(
            &mut state,
            AppMessage::AerisSettingsSaved {
                error: Some("bad config".into()),
            },
        );
        assert!(!state.settings_state.saving);
        assert_eq!(
            state.settings_state.aeris_save_error.as_deref(),
            Some("bad config")
        );
        state.settings_state.saving = true;
        apply(&mut state, AppMessage::SettingsSaveFinished);
        assert!(!state.settings_state.saving);

        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::Registry,
            },
        );
        assert!(!state.adapter_view.registry_loading);
        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::Repo("soar".into()),
            },
        );
        assert!(!state.adapter_view.repos_loading["soar"]);
        let before = state.adapter_view.repos_version;
        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::Sync,
            },
        );
        assert!(state.adapter_view.syncing.is_none());
        assert_eq!(state.adapter_view.repos_version, before + 1);
        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::Profile("soar".into()),
            },
        );
        assert!(!state.adapter_view.profiles_loading["soar"]);
        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::SwitchProfile,
            },
        );
        assert!(state.adapter_view.switching_profile.is_none());
        apply(
            &mut state,
            AppMessage::WorkFinished {
                scope: WorkScope::ManifestApply,
            },
        );
        assert!(!state.manifest_state.applying);

        apply(
            &mut state,
            AppMessage::AdapterSettingsSaved {
                adapter_id: "soar".into(),
                error: Some("bad".into()),
            },
        );
        assert_eq!(
            state.settings_state.adapter_save_error.as_deref(),
            Some("bad")
        );

        state.browse_state.search_results = vec![package()];
        state.browse_state.installing = Some("soar:pkg".into());
        state
            .browse_state
            .package_progress
            .insert("soar:pkg".into(), OperationStatus::Starting);
        let browse_version = state.browse_state.result_version;
        apply(
            &mut state,
            AppMessage::OperationFinished {
                kind: actions::OperationKind::Install,
                key: "soar:pkg".into(),
                package: Some(("soar".into(), "pkg".into())),
                status: OperationStatus::Completed,
                toast: Some((ToastLevel::Success, "Installed pkg".into())),
                reload_installed: false,
            },
        );
        assert!(state.browse_state.installing.is_none());
        assert!(state.browse_state.search_results[0].installed);
        assert!(!state.browse_state.package_progress.contains_key("soar:pkg"));
        assert_eq!(state.toasts.last().unwrap().message, "Installed pkg");
        assert_eq!(state.browse_state.result_version, browse_version + 1);

        state.installed_state.removing = Some("soar@pkg@1.0".into());
        apply(
            &mut state,
            AppMessage::OperationFinished {
                kind: actions::OperationKind::Remove,
                key: "soar:pkg".into(),
                package: Some(("soar".into(), "pkg".into())),
                status: OperationStatus::Completed,
                toast: None,
                reload_installed: false,
            },
        );
        assert!(state.installed_state.removing.is_none());
        assert!(!state.browse_state.search_results[0].installed);

        state.updates_state.updating = Some("soar:pkg".into());
        state.installed_state.updating = Some("soar:pkg".into());
        apply(
            &mut state,
            AppMessage::OperationFinished {
                kind: actions::OperationKind::Update,
                key: "soar:pkg".into(),
                package: None,
                status: OperationStatus::Completed,
                toast: None,
                reload_installed: false,
            },
        );
        assert!(state.updates_state.updating.is_none());
        assert!(state.installed_state.updating.is_none());

        state.updates_state.updating = Some("soar:".into());
        apply(
            &mut state,
            AppMessage::OperationFinished {
                kind: actions::OperationKind::UpdateEverything,
                key: "soar:".into(),
                package: None,
                status: OperationStatus::Completed,
                toast: None,
                reload_installed: false,
            },
        );
        assert!(state.updates_state.updating.is_none());

        apply(
            &mut state,
            AppMessage::Launched {
                label: "demo".into(),
                error: None,
            },
        );
        assert_eq!(state.toasts.last().unwrap().message, "Launched demo");
        apply(
            &mut state,
            AppMessage::Launched {
                label: "demo".into(),
                error: Some("missing".into()),
            },
        );
        assert_eq!(
            state.toasts.last().unwrap().message,
            "Failed to run demo: missing"
        );

        let toast_id = state.toasts.last().unwrap().id;
        apply(&mut state, AppMessage::RemoveToast { id: toast_id });
        assert!(!state.toasts.iter().any(|toast| toast.id == toast_id));

        state.confirm_dialog = Some(ConfirmAction::Install(package(), PackageMode::User));
        apply(&mut state, AppMessage::ConfirmAnswer { accepted: false });
        assert!(state.confirm_dialog.is_none());

        apply(
            &mut state,
            AppMessage::QuestionAnswer {
                answer: "yes\n".into(),
            },
        );
        assert_eq!(rx.recv().unwrap(), "yes");
        assert!(state.question.is_none());

        state.settings_state.edit = Some(SettingsEdit {
            scope: SettingsEditScope::Adapter,
            key: "cache_dir".into(),
            label: "Cache directory".into(),
            field_type: crate::core::config::ConfigFieldType::Text,
            input: "/tmp/old".into(),
        });
        apply(
            &mut state,
            AppMessage::ApplySettingsEdit {
                value: "/tmp/new".into(),
            },
        );
        assert!(state.settings_state.edit.is_none());
        assert!(
            state
                .settings_state
                .adapter_config
                .values
                .contains_key("cache_dir")
        );

        apply(
            &mut state,
            AppMessage::ApplyManifestEdit {
                editing: None,
                fields: std::array::from_fn(|index| {
                    if index == 0 {
                        "demo".to_string()
                    } else {
                        String::new()
                    }
                }),
                include_prerelease: false,
                pinned: false,
                binary_only: false,
            },
        );
        assert!(state.manifest_state.edit.is_none());
        assert!(state.manifest_state.save_error.is_some());

        let missing = std::path::PathBuf::from("/does/not/exist/aeris-binary");
        apply(
            &mut state,
            AppMessage::LaunchBinary {
                path: missing.clone(),
                package_key: "soar:demo@1.0".into(),
            },
        );
        assert!(
            state
                .toasts
                .last()
                .unwrap()
                .message
                .starts_with(&format!("Failed to run {}: ", missing.display()))
        );

        state.manifest_state.edit = None;
        let (watch_tx, watch_rx) = std::sync::mpsc::channel();
        watch_tx.send(()).unwrap();
        state.manifest_watcher_rx = Some(watch_rx);
        apply(&mut state, AppMessage::ManifestChanged);
        assert!(state.manifest_reload_due.is_some());
        state.manifest_reload_due = Some(Instant::now() - Duration::from_secs(1));
        apply(&mut state, AppMessage::ManifestChanged);
        assert!(state.manifest_reload_due.is_none());
        apply(&mut state, AppMessage::ReloadManifest);
        assert!(matches!(
            state.manifest_state.status,
            ManifestStatus::Idle | ManifestStatus::Failed(_) | ManifestStatus::Loading
        ));

        apply(
            &mut state,
            AppMessage::AdapterAvailability {
                adapter_id: "soar".into(),
                available: false,
                reason: Some("soar is not installed".into()),
            },
        );
        assert!(!state.adapter_manager.is_enabled("soar"));
        assert_eq!(state.soar_problem.as_deref(), Some("soar is not installed"));

        apply(
            &mut state,
            AppMessage::RunPaths {
                package_name: "demo".into(),
                package_key: "soar:demo@1.0".into(),
                install_path: PathBuf::from("/tmp/demo"),
                paths: Err(AdapterError::NotSupported),
            },
        );
        assert_eq!(
            state.toasts.last().unwrap().message,
            "demo cannot be run: its manager did not say where it links commands"
        );

        apply(
            &mut state,
            AppMessage::Toast {
                level: ToastLevel::Info,
                message: "plain".into(),
            },
        );
        assert_eq!(state.toasts.last().unwrap().message, "plain");
    }

    /// All eleven confirmations dispatch: single-package and manifest actions
    /// reach their handlers, and the four batch actions set one shared flag
    /// and clear their selection in a single grouped operation.
    #[test]
    fn every_confirmation_dispatches_to_its_handler() {
        use crate::core::package::{Package, Update};
        use crate::core::privilege::PackageMode;

        crate::runtime::ensure_init();
        let package = |id: &str| Package {
            id: id.into(),
            name: id.into(),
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
        };

        let dispatch = |state: &mut AppState, action: ConfirmAction| {
            state.confirm_dialog = Some(action);
            apply(state, AppMessage::ConfirmAnswer { accepted: true });
            assert!(state.confirm_dialog.is_none());
        };

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::Install(package("one"), PackageMode::User),
        );
        assert_eq!(state.browse_state.installing.as_deref(), Some("soar:one"));

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::Update(package("two"), PackageMode::User),
        );

        let mut state = AppState::default();
        state.updates_state.updates.push(Update {
            package: package("three"),
            current_version: "1.0".into(),
            new_version: "2.0".into(),
            download_size: None,
            is_security: false,
            changelog_url: None,
        });
        dispatch(&mut state, ConfirmAction::UpdateAll(PackageMode::User));
        assert_eq!(state.updates_state.updating.as_deref(), Some("__all__"));

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::UpdateEverythingIn {
                adapter_id: "soar".into(),
                adapter_name: "Soar".into(),
                mode: PackageMode::User,
            },
        );
        assert!(state.updates_state.updating.is_none());

        let mut state = AppState::default();
        state.browse_state.search_results.push(package("four"));
        state.browse_state.selected.insert("soar:four".into());
        dispatch(&mut state, ConfirmAction::BatchInstall { count: 1 });
        assert_eq!(state.browse_state.installing.as_deref(), Some("__batch__"));
        assert!(state.browse_state.selected.is_empty());

        let mut state = AppState::default();
        state.updates_state.updates.push(Update {
            package: package("five"),
            current_version: "1.0".into(),
            new_version: "2.0".into(),
            download_size: None,
            is_security: false,
            changelog_url: None,
        });
        state.updates_state.selected.insert("soar:five".into());
        dispatch(&mut state, ConfirmAction::BatchUpdate { count: 1 });
        assert_eq!(state.updates_state.updating.as_deref(), Some("__batch__"));
        assert!(state.updates_state.selected.is_empty());

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::RemoveInstalled {
                pkg: package("six"),
                unique_key: "soar:six@1.0".into(),
                mode: PackageMode::User,
            },
        );
        assert_eq!(
            state.installed_state.removing.as_deref(),
            Some("soar:six@1.0")
        );

        let mut state = AppState::default();
        state
            .installed_state
            .packages
            .push(crate::core::package::InstalledPackage {
                package: package("seven"),
                installed_at: "today".into(),
                install_size: 0,
                install_path: None,
                pinned: false,
                auto_installed: false,
                is_healthy: true,
                profile: None,
            });
        state
            .installed_state
            .selected
            .insert("soar:seven@1.0".into());
        dispatch(&mut state, ConfirmAction::BatchRemoveInstalled { count: 1 });
        assert_eq!(state.installed_state.removing.as_deref(), Some("__batch__"));
        assert!(state.installed_state.selected.is_empty());

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::ApplyManifest {
                prune: false,
                remove_names: Vec::new(),
            },
        );

        let mut state = AppState::default();
        dispatch(
            &mut state,
            ConfirmAction::RemoveManifestEntry {
                name: "eight".into(),
            },
        );

        let mut state = AppState::default();
        dispatch(&mut state, ConfirmAction::ImportInstalledManifest);
    }

    /// The shell's navigation, scope and dismissal messages reach the state.
    #[test]
    fn shell_messages_navigate_toggle_and_dismiss() {
        let mut state = AppState::default();

        apply(&mut state, AppMessage::SetView { view: View::Browse });
        assert_eq!(state.current_view, View::Browse);

        state.adapter_manager.set_adapter_enabled("system", false);
        apply(&mut state, AppMessage::ToggleMode);
        assert_eq!(state.current_mode, PackageMode::User);

        state.settings_state.edit = Some(SettingsEdit {
            scope: SettingsEditScope::Adapter,
            key: "cache_dir".into(),
            label: "Cache directory".into(),
            field_type: crate::core::config::ConfigFieldType::Text,
            input: "/tmp/cache".into(),
        });
        apply(
            &mut state,
            AppMessage::DismissEscape {
                item: EscapeTarget::SettingsEdit,
            },
        );
        assert!(state.settings_state.edit.is_none());

        state.run_picker = Some(crate::app::RunPicker {
            package_name: "demo".into(),
            package_key: "soar:demo@1.0".into(),
            binaries: vec![PathBuf::from("/usr/bin/demo")],
        });
        apply(
            &mut state,
            AppMessage::DismissEscape {
                item: EscapeTarget::RunPicker,
            },
        );
        assert!(state.run_picker.is_none());

        state.browse_state.selected.insert("soar:demo".into());
        apply(
            &mut state,
            AppMessage::DismissEscape {
                item: EscapeTarget::BrowseSelection,
            },
        );
        assert!(state.browse_state.selected.is_empty());

        state
            .installed_state
            .selected
            .insert("soar:demo@1.0".into());
        apply(
            &mut state,
            AppMessage::DismissEscape {
                item: EscapeTarget::InstalledSelection,
            },
        );
        assert!(state.installed_state.selected.is_empty());

        state.browse_state.selected_package = Some(Package {
            id: "demo".into(),
            name: "demo".into(),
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
        });
        apply(
            &mut state,
            AppMessage::DismissEscape {
                item: EscapeTarget::BrowseDetail,
            },
        );
        assert!(state.browse_state.selected_package.is_none());
    }

    /// The root view mounts the shell and the overlays in one element tree.
    #[test]
    fn root_view_mounts_shell_and_overlays() {
        let state = AppState::default();
        let _ = view(&state);
    }

    /// The mirrors follow the state after each message and each tick.
    #[test]
    fn signals_mirror_navigation_overlay_and_toast_changes() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);

        apply(&mut state, AppMessage::SetView { view: View::Browse });
        signals.sync(&state);
        assert_eq!(signals.current_view.get(), View::Browse);

        apply(&mut state, AppMessage::ConfirmAnswer { accepted: false });
        state.confirm_dialog = Some(ConfirmAction::UpdateAll(PackageMode::User));
        signals.sync(&state);
        assert!(signals.confirm_open.get());
        assert_eq!(
            signals.confirm_message.get().as_deref(),
            Some("Update all packages? (User)")
        );

        state.toasts.push(Toast {
            id: 1,
            level: ToastLevel::Info,
            message: "hello".into(),
            created_at: Instant::now() - TOAST_DURATION - Duration::from_millis(1),
            duration: TOAST_DURATION,
        });
        signals.sync(&state);
        assert!(signals.toasts_open.get());
        assert_eq!(signals.toasts.get().len(), 1);
        assert_eq!(signals.toasts.get()[0].message, "hello");

        tick(&mut state);
        signals.sync(&state);
        assert!(!signals.toasts_open.get());
    }

    /// A detail selection and a batch progress are mirrored for the views.
    #[test]
    fn signals_mirror_selection_and_batch_progress() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);

        state.browse_state.selected.insert("soar:demo".into());
        state.installed_state.selected.insert("soar:other".into());
        state.batch_progress = Some(("soar".into(), 1, 2, 0));
        signals.sync(&state);

        assert_eq!(
            signals.browse_selection.get(),
            vec!["soar:demo".to_string()]
        );
        assert_eq!(
            signals.installed_selection.get(),
            vec!["soar:other".to_string()]
        );
        let batch = signals.batch_progress.get().unwrap();
        assert_eq!(batch.adapter_id, "soar");
        assert_eq!((batch.completed, batch.total, batch.failed), (1, 2, 0));
    }

    /// The Tokio progress receiver is drained through the message pump.
    #[test]
    fn drain_sources_applies_queued_progress_events() {
        use crate::core::adapter::ProgressEvent;

        let mut state = AppState::default();
        state.progress_sender.send(ProgressEvent::Status {
            adapter_id: "soar".into(),
            package_id: "demo".into(),
            message: "a line".into(),
        });
        assert!(state.output_log.is_empty());

        drain_sources(&mut state);

        let lines = &state.output_log["soar:demo"];
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0], "a line");
    }

    /// A fresh open is never mistaken for an Escape dismissal.
    #[test]
    fn fresh_overlay_open_survives_reconcile() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);
        state.question = Some(Question {
            adapter_id: "soar".into(),
            package_id: "pkg".into(),
            asked: "Continue?".into(),
            answer: std::sync::mpsc::channel().0,
        });
        signals.reconcile(&mut state);
        assert!(state.question.is_some());
        signals.sync(&state);
        signals.question_open.set(false);
        signals.reconcile(&mut state);
        assert!(state.question.is_none());
    }

    /// The answer mirror is the state's signal, so typed text is not erased.
    #[test]
    fn answer_input_is_a_shared_handle() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);

        signals.answer_input.set("yes".into());
        signals.sync(&state);
        assert_eq!(signals.answer_input.get(), "yes");
        assert_eq!(state.answer_input.get(), "yes");

        apply(
            &mut state,
            AppMessage::ProgressAsked {
                adapter_id: "soar".into(),
                package_id: "demo".into(),
                question: "Continue?".into(),
                answer: std::sync::mpsc::channel().0,
            },
        );
        signals.sync(&state);
        assert_eq!(signals.answer_input.get(), "");
    }

    /// A question applied just before a tick is not mistaken for an Escape.
    #[test]
    fn reconcile_leaves_a_freshly_synced_question_open() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);

        apply(
            &mut state,
            AppMessage::ProgressAsked {
                adapter_id: "soar".into(),
                package_id: "demo".into(),
                question: "Continue?".into(),
                answer: std::sync::mpsc::channel().0,
            },
        );
        signals.sync(&state);
        signals.reconcile(&mut state);

        assert!(state.question.is_some());
        assert!(signals.question_open.get());
    }

    /// An overlay-written open flag is reconciled into a state dismissal.
    #[test]
    fn reconcile_turns_an_overlay_escape_into_a_state_dismissal() {
        let mut state = AppState::default();
        let signals = UiSignals::from_state(&state);

        state.confirm_dialog = Some(ConfirmAction::UpdateAll(PackageMode::User));
        signals.sync(&state);
        assert!(signals.confirm_open.get());

        signals.confirm_open.set(false);
        signals.reconcile(&mut state);
        signals.sync(&state);

        assert!(state.confirm_dialog.is_none());
        assert!(!signals.confirm_open.get());
    }
    /// Entering the Manifest page starts the first diff load from Idle.
    #[test]
    fn selecting_the_manifest_view_starts_the_first_load() {
        let mut state = AppState::default();
        assert!(matches!(
            state.manifest_state.status,
            crate::views::manifest::ManifestStatus::Idle
        ));

        apply(
            &mut state,
            AppMessage::SetView {
                view: View::Manifest,
            },
        );

        assert!(!matches!(
            state.manifest_state.status,
            crate::views::manifest::ManifestStatus::Idle
        ));
    }

    /// A load result maps each error kind onto its own status variant.
    #[test]
    fn manifest_diff_errors_keep_their_status_variant() {
        use crate::manifest_file::ManifestLoadError;
        let mut state = AppState::default();

        apply(
            &mut state,
            AppMessage::ManifestDiff {
                diff: Err(ManifestLoadError::FileMissing),
            },
        );
        assert!(matches!(
            state.manifest_state.status,
            crate::views::manifest::ManifestStatus::FileMissing
        ));

        apply(
            &mut state,
            AppMessage::ManifestDiff {
                diff: Err(ManifestLoadError::Parse("bad".into())),
            },
        );
        assert!(matches!(
            state.manifest_state.status,
            crate::views::manifest::ManifestStatus::ParseError(_)
        ));

        apply(
            &mut state,
            AppMessage::ManifestDiff {
                diff: Err(ManifestLoadError::Other("oops".into())),
            },
        );
        assert!(matches!(
            state.manifest_state.status,
            crate::views::manifest::ManifestStatus::Failed(_)
        ));
    }
}

/// Headless UI coverage driven by [`smudge_test::Harness`].
///
/// These cases mount the real root through [`view_with_signals`] on a virtual
/// clock and then move the application only through [`apply`] and
/// [`UiSignals::sync`], the same two steps the window's channel handler uses.
/// They assert on the mirrors and on [`Harness::layout_dump`]; no screenshot,
/// window or display is involved.
#[cfg(test)]
mod harness_tests {
    use super::*;
    use smudge::core::input::Key;
    use smudge_test::Harness;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};

    use crate::core::adapter::{Adapter, AdapterInfo};
    use crate::core::capabilities::Capabilities;
    use crate::core::package::{InstallResult, Package};
    use crate::core::privilege::PackageMode;

    /// The viewport the harness cases use, large enough for the whole shell.
    const WIDTH: f32 = 1024.0;
    const HEIGHT: f32 = 768.0;

    /// The mounted app: a harness, its live mirrors, the state behind a
    /// shared handle, and the sender the build created for worker replies.
    struct Mounted {
        harness: Harness,
        signals: UiSignals,
        state: Rc<RefCell<AppState>>,
        sender: UiSender<AppMessage>,
    }

    /// A stub adapter that records each search query it is asked for.
    struct RecordingAdapter {
        info: AdapterInfo,
        queries: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl Adapter for RecordingAdapter {
        fn info(&self) -> &AdapterInfo {
            &self.info
        }
        fn capabilities(&self) -> &Capabilities {
            &self.info.capabilities
        }
        async fn search(
            &self,
            query: &str,
            _: Option<usize>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<Package>> {
            self.queries
                .lock()
                .expect("query log poisoned")
                .push(query.to_string());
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
        ) -> crate::core::adapter::Result<Vec<crate::core::package::InstalledPackage>> {
            Ok(Vec::new())
        }
        async fn list_updates(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<crate::core::package::Update>> {
            Ok(Vec::new())
        }
    }

    /// A manager that can search in the user scope.
    fn searchable_info() -> AdapterInfo {
        let mut capabilities = Capabilities::default();
        capabilities.can_search = true;
        capabilities.supports_user_packages = true;
        AdapterInfo {
            id: "harness-stub".into(),
            name: "Harness Stub".into(),
            version: "1".into(),
            manifest_version: "1".into(),
            capabilities,
            enabled: true,
            is_builtin: false,
            plugin_path: None,
            description: String::new(),
            icon: None,
        }
    }

    /// Mounts the root for `initial`, with a channel created inside the build
    /// where the app owner is current. The mirrors are created outside it so
    /// a test can call [`UiSignals::sync`] after applying a message and watch
    /// the bindings repaint on the next frame, exactly as the window does.
    fn mount(initial: AppState) -> Mounted {
        crate::runtime::ensure_init();
        let state = Rc::new(RefCell::new(initial));
        let signals = UiSignals::from_state(&state.borrow());

        let build_state = Rc::clone(&state);
        let build_signals = signals.clone();
        let sender_slot: Rc<RefCell<Option<UiSender<AppMessage>>>> = Rc::new(RefCell::new(None));
        let slot_for_build = Rc::clone(&sender_slot);

        let harness = Harness::new(WIDTH, HEIGHT, 1.0, move || {
            let sender = smudge::core::channel::channel(message_handler(
                Rc::clone(&build_state),
                build_signals.clone(),
            ));
            build_state.borrow_mut().ui_sender = Some(sender.clone());
            *slot_for_build.borrow_mut() = Some(sender);
            view_with_signals(&build_state.borrow(), build_signals)
        });

        let sender = sender_slot
            .borrow_mut()
            .take()
            .expect("the build created one UI channel");
        let mut harness = harness;
        harness
            .app()
            .set_theme(crate::theme::smudge_theme(AppTheme::System));
        Mounted {
            harness,
            signals,
            state,
            sender,
        }
    }

    /// Sends a message through the channel the build created, so the handler
    /// applies it with the app owner current and timers can register.
    fn send(mounted: &Mounted, message: AppMessage) {
        mounted
            .sender
            .send(message)
            .expect("the UI channel is live");
    }

    /// The startup view is the one the state was built with, and the page
    /// mounted for it is the one visible in the first layout dump.
    #[test]
    fn startup_view_selection_reaches_the_layout() {
        let mut initial = AppState::default();
        initial.current_view = View::Settings;
        let mut mounted = mount(initial);
        mounted.harness.frame();

        assert_eq!(mounted.signals.current_view.get(), View::Settings);
        let dump = mounted.harness.layout_dump();
        assert!(
            dump.contains("ScrollView"),
            "the settings page is scrollable and must be mounted: {dump}"
        );

        let mut dashboard = mount(AppState::default());
        dashboard.harness.frame();
        assert_eq!(dashboard.signals.current_view.get(), View::Dashboard);
        assert_ne!(
            dashboard.harness.layout_dump(),
            dump,
            "the dashboard and settings pages must have different layouts"
        );
    }

    /// A `SetView` message followed by `apply` and `sync` navigates the
    /// sidebar and swaps the page, without any pointer or display.
    #[test]
    fn set_view_message_navigates_the_sidebar() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        let dashboard_dump = mounted.harness.layout_dump();

        send(&mounted, AppMessage::SetView { view: View::Browse });
        mounted.harness.frame();
        assert_eq!(mounted.signals.current_view.get(), View::Browse);
        assert_eq!(mounted.state.borrow().current_view, View::Browse);
        assert_ne!(
            mounted.harness.layout_dump(),
            dashboard_dump,
            "navigating to Browse must repaint the page"
        );

        send(
            &mounted,
            AppMessage::SetView {
                view: View::Settings,
            },
        );
        mounted.harness.frame();
        assert_eq!(mounted.signals.current_view.get(), View::Settings);
        let dump = mounted.harness.layout_dump();
        assert!(
            dump.contains("ScrollView"),
            "the settings page must be mounted: {dump}"
        );
    }

    /// A confirmation opens with its signal and an overlay, and an Escape
    /// dismissal is reconciled into the same state change `ConfirmAnswer`
    /// would make.
    #[test]
    fn confirm_dialog_opens_and_closes_headlessly() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        assert!(!mounted.signals.confirm_open.get());
        let closed_lines = mounted.harness.layout_dump().lines().count();

        {
            let mut state = mounted.state.borrow_mut();
            state.confirm_dialog = Some(ConfirmAction::UpdateAll(PackageMode::User));
            mounted.signals.sync(&state);
        }
        mounted.harness.frame();

        assert!(mounted.signals.confirm_open.get());
        assert_eq!(
            mounted.signals.confirm_message.get().as_deref(),
            Some("Update all packages? (User)")
        );
        let opened = mounted.harness.layout_dump();
        assert!(
            opened.lines().count() > closed_lines,
            "the dialog adds nodes to the layout: {opened}"
        );

        mounted.signals.confirm_open.set(false);
        {
            let mut state = mounted.state.borrow_mut();
            mounted.signals.reconcile(&mut state);
            mounted.signals.sync(&state);
        }
        mounted.harness.frame();

        assert!(mounted.state.borrow().confirm_dialog.is_none());
        assert!(!mounted.signals.confirm_open.get());
        assert_eq!(
            mounted.harness.layout_dump().lines().count(),
            closed_lines,
            "the dialog's nodes must be gone after it closes"
        );
    }

    /// `Harness::press_key` delivers key events headlessly through the real
    /// input pipeline. A focused sidebar button receives Enter and Space
    /// without any window or display, and the app keeps framing afterwards.
    #[test]
    fn press_key_drives_the_root_handler_headlessly() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        mounted
            .harness
            .click(smudge::core::geometry::Point { x: 50.0, y: 43.0 });
        mounted.harness.frame();
        assert!(
            mounted.harness.app().focused().is_some(),
            "the sidebar button must hold the focus"
        );

        mounted.harness.press_key(Key::Enter);
        mounted.harness.frame();
        mounted.harness.press_key(Key::Escape);
        mounted.harness.frame();
        assert_eq!(mounted.signals.current_view.get(), View::Dashboard);
        assert!(!mounted.harness.layout_dump().is_empty());
    }

    /// `ToggleOutput` opens and closes the embedded log panel, visible both
    /// on the signal and in the state the mirrors follow.
    #[test]
    fn toggle_output_opens_and_closes_the_log() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send(
            &mounted,
            AppMessage::ToggleOutput {
                key: "test:pkg".into(),
            },
        );
        mounted.harness.frame();
        assert_eq!(
            mounted.signals.output_open.get().as_deref(),
            Some("test:pkg")
        );
        assert_eq!(mounted.state.borrow().open_log.as_deref(), Some("test:pkg"));

        send(
            &mounted,
            AppMessage::ToggleOutput {
                key: "test:pkg".into(),
            },
        );
        mounted.harness.frame();
        assert_eq!(mounted.signals.output_open.get(), None);
        assert_eq!(mounted.state.borrow().open_log, None);
    }

    /// An output panel built from its own mirrors paints its scrollable body
    /// only while its key is the open one, asserted through the layout dump.
    #[test]
    fn output_log_renders_its_lines_when_open() {
        use crate::views::output::render_output_log_owned;

        let open = RwSignal::new(Some("demo:pkg".to_string()));
        let lines = RwSignal::new(vec!["downloading".to_string(), "done".to_string()]);
        let build_open = open.clone();
        let build_lines = lines.clone();
        let mut harness = Harness::new(WIDTH, HEIGHT, 1.0, move || {
            let sender = smudge::core::channel::channel::<AppMessage>(|_| {});
            render_output_log_owned(
                Some(sender),
                build_open.clone(),
                build_lines.clone(),
                "demo:pkg",
                "demo · pkg",
            )
        });
        harness
            .app()
            .set_theme(crate::theme::smudge_theme(AppTheme::System));
        harness.frame();

        let dump = harness.layout_dump();
        assert!(
            dump.contains("ScrollView"),
            "the log body is scrollable while open: {dump}"
        );
        let open_lines = dump.lines().count();

        open.set(None);
        harness.frame();
        let closed = harness.layout_dump();
        assert!(
            !closed.contains("ScrollView"),
            "the body must be hidden when another key is open: {closed}"
        );
        assert!(
            closed.lines().count() < open_lines,
            "hiding the body removes nodes from the layout"
        );
    }

    /// Typing a query starts a debounce timer that does not fire before
    /// 250 ms and does fire when the harness advances exactly that long.
    #[test]
    fn search_is_debounced_by_a_250ms_timer() {
        crate::runtime::ensure_init();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let mut initial = AppState::default();
        let stub = RecordingAdapter {
            info: searchable_info(),
            queries: Arc::clone(&recorded),
        };
        initial
            .adapter_manager
            .register(Arc::new(stub) as Arc<dyn Adapter>);

        let mut mounted = mount(initial);
        mounted.harness.frame();

        let state_for_apply = Rc::clone(&mounted.state);
        let signals_for_apply = mounted.signals.clone();
        mounted.harness.app().configure(|_| {
            let mut state = state_for_apply.borrow_mut();
            apply(
                &mut state,
                AppMessage::SearchEdited {
                    query: "ripgrep".into(),
                },
            );
            signals_for_apply.sync(&state);
        });
        mounted.harness.frame();
        assert!(
            mounted.state.borrow().browse_state.loading,
            "a search is pending"
        );
        assert!(mounted.state.borrow().search_timer.is_some());
        assert!(
            recorded.lock().expect("query log poisoned").is_empty(),
            "no adapter call may happen before the debounce"
        );

        mounted.harness.advance(Duration::from_millis(249));
        assert!(
            recorded.lock().expect("query log poisoned").is_empty(),
            "the adapter must not be called 1 ms before the debounce"
        );

        let _fired = mounted.harness.advance(Duration::from_millis(1));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while recorded.lock().expect("query log poisoned").is_empty()
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            recorded.lock().expect("query log poisoned").as_slice(),
            &["ripgrep".to_string()],
            "the query must reach the adapter at 250 ms"
        );
    }

    /// The sender created in the build is live, so worker messages reach the
    /// same mirrors through a frame without any display.
    #[test]
    fn channel_sender_delivers_through_a_frame() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        let sender = mounted.sender.clone();
        sender
            .send(AppMessage::SetView {
                view: View::Updates,
            })
            .expect("the channel is live");
        mounted.harness.frame();
        assert_eq!(mounted.signals.current_view.get(), View::Updates);
        assert_eq!(mounted.state.borrow().current_view, View::Updates);
    }

    /// Sends one worker event through the real channel and paints the frame
    /// that delivers it. The message map wraps a `ProgressEvent` into
    /// `AppMessage::Progress`, so this drives the same path a manager uses.
    fn send_progress(mounted: &mut Mounted, event: ProgressEvent) {
        mounted
            .sender
            .send(AppMessage::Progress(event))
            .expect("the UI channel is live");
        mounted.harness.frame();
    }

    /// `Download` moves the package into the downloading state in every view
    /// that shows progress, and the mirror follows it on the next frame.
    #[test]
    fn channel_delivers_download_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::Download {
                adapter_id: "harness".into(),
                package_id: "download-pkg".into(),
                current_bytes: 50,
                total_bytes: 100,
            },
        );

        let key = "harness:download-pkg";
        for progress in [
            &mounted.state.borrow().browse_state.package_progress,
            &mounted.state.borrow().installed_state.package_progress,
            &mounted.state.borrow().updates_state.package_progress,
        ] {
            assert!(
                matches!(
                    progress.get(key),
                    Some(OperationStatus::Downloading {
                        current: 50,
                        total: 100
                    })
                ),
                "the download must be recorded in each view: {progress:?}"
            );
        }
        assert!(
            mounted
                .signals
                .browse_progress
                .get()
                .iter()
                .any(
                    |line| line.package_id == "download-pkg" && line.status.contains("Downloading")
                ),
            "the mirror must show the downloading label"
        );
    }

    /// `Phase` writes the readable stage name into the progress record.
    #[test]
    fn channel_delivers_phase_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::Phase {
                adapter_id: "harness".into(),
                package_id: "phase-pkg".into(),
                phase: "install_package".into(),
                progress_percent: 50.0,
            },
        );

        let key = "harness:phase-pkg";
        assert_eq!(
            mounted
                .state
                .borrow()
                .browse_state
                .package_progress
                .get(key)
                .map(OperationStatus::label),
            Some("Install package".to_string())
        );
        assert!(
            mounted
                .signals
                .browse_progress
                .get()
                .iter()
                .any(|line| line.package_id == "phase-pkg" && line.status == "Install package"),
            "the mirror must show the readable phase"
        );
    }

    /// `Status` appends one raw line to the output log and publishes its key.
    #[test]
    fn channel_delivers_status_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::Status {
                adapter_id: "harness".into(),
                package_id: "status-pkg".into(),
                message: "fetching index".into(),
            },
        );

        let key = "harness:status-pkg";
        assert_eq!(
            mounted.state.borrow().output_log[key]
                .back()
                .map(String::as_str),
            Some("fetching index")
        );
        assert!(
            mounted.signals.output_keys.get().contains(&key.to_string()),
            "the output key must reach the mirror so the log can open"
        );
    }

    /// `Asked` puts the question in state and opens the question dialog.
    #[test]
    fn channel_delivers_asked_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        let (answer, _receiver) = std::sync::mpsc::channel();
        send_progress(
            &mut mounted,
            ProgressEvent::Asked {
                adapter_id: "harness".into(),
                package_id: "asked-pkg".into(),
                question: "Continue?".into(),
                answer,
            },
        );

        assert_eq!(
            mounted
                .state
                .borrow()
                .question
                .as_ref()
                .map(|q| q.asked.as_str()),
            Some("Continue?")
        );
        assert!(mounted.signals.question_open.get());
        assert_eq!(
            mounted.signals.question.get().map(|q| q.asked),
            Some("Continue?".to_string())
        );
    }

    /// `Completed` marks the work finished in every progress view.
    #[test]
    fn channel_delivers_completed_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::Completed {
                adapter_id: "harness".into(),
                package_id: "completed-pkg".into(),
            },
        );

        let key = "harness:completed-pkg";
        assert!(
            mounted
                .state
                .borrow()
                .browse_state
                .package_progress
                .get(key)
                .expect("a record is kept")
                .is_finished(),
            "a completed operation must be recorded as finished"
        );
        assert!(
            mounted
                .signals
                .browse_progress
                .get()
                .iter()
                .any(|line| line.package_id == "completed-pkg" && line.status == "Completed"),
            "the mirror must show the completed label"
        );
    }

    /// `Failed` records the reason the manager gave, in every progress view.
    #[test]
    fn channel_delivers_failed_progress() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::Failed {
                adapter_id: "harness".into(),
                package_id: "failed-pkg".into(),
                error: "bad checksum".into(),
            },
        );

        let key = "harness:failed-pkg";
        assert_eq!(
            mounted
                .state
                .borrow()
                .updates_state
                .package_progress
                .get(key)
                .map(OperationStatus::label),
            Some("Failed: bad checksum".to_string())
        );
        assert!(
            mounted
                .signals
                .browse_progress
                .get()
                .iter()
                .any(
                    |line| line.package_id == "failed-pkg" && line.status == "Failed: bad checksum"
                ),
            "the mirror must show the failure reason"
        );
    }

    /// `BatchProgress` clears the header batch only when the work is done and
    /// the total is positive; a zero total never counts as a finished batch.
    #[test]
    fn channel_delivers_batch_progress_and_clears_it_only_when_complete() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        send_progress(
            &mut mounted,
            ProgressEvent::BatchProgress {
                adapter_id: "harness".into(),
                completed: 1,
                total: 3,
                failed: 0,
            },
        );
        assert_eq!(
            mounted.state.borrow().batch_progress.clone(),
            Some(("harness".into(), 1, 3, 0))
        );
        let batch = mounted
            .signals
            .batch_progress
            .get()
            .expect("a batch is shown");
        assert_eq!((batch.completed, batch.total, batch.failed), (1, 3, 0));

        send_progress(
            &mut mounted,
            ProgressEvent::BatchProgress {
                adapter_id: "harness".into(),
                completed: 3,
                total: 3,
                failed: 0,
            },
        );
        assert_eq!(mounted.state.borrow().batch_progress, None);
        assert!(mounted.signals.batch_progress.get().is_none());

        send_progress(
            &mut mounted,
            ProgressEvent::BatchProgress {
                adapter_id: "harness".into(),
                completed: 0,
                total: 0,
                failed: 0,
            },
        );
        assert_eq!(
            mounted.state.borrow().batch_progress.clone(),
            Some(("harness".into(), 0, 0, 0)),
            "a batch clears only when completed >= total > 0"
        );
    }

    /// Each of the seven real view arms is reached through `SetView` and
    /// mounts its own page. The layout dump carries widget markers rather
    /// than label text, so each page is identified by a widget only it draws
    /// (for example Browse's `TextInput`) and by its distinct node count.
    /// All seven dumps differ.
    #[test]
    fn shell_navigation_mounts_all_seven_real_view_arms() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();

        let cases = [
            (View::Dashboard, "ScrollView"),
            (View::Browse, "TextInput"),
            (View::Installed, "Panel"),
            (View::Updates, "Panel"),
            (View::AdapterInfo, "ScrollView"),
            (View::Manifest, "ScrollView"),
            (View::Settings, "ScrollView"),
        ];
        let mut seen = std::collections::HashSet::new();
        for (view, marker) in cases {
            send(&mounted, AppMessage::SetView { view });
            mounted.harness.frame();
            assert_eq!(mounted.signals.current_view.get(), view);
            assert_eq!(mounted.state.borrow().current_view, view);

            let dump = mounted.harness.layout_dump();
            assert!(
                dump.contains(marker),
                "{view} must draw its {marker} marker: {dump}"
            );
            assert!(
                dump.lines().count() > 20,
                "{view} must mount its own page, not a placeholder: {dump}"
            );
            assert!(
                seen.insert(dump),
                "{view} must not reuse another page's layout"
            );
        }
        assert_eq!(seen.len(), 7, "all seven arms must have distinct layouts");

        let shell = include_str!("app/shell.rs");
        for function in [
            "render_dashboard",
            "render_browse",
            "render_installed",
            "render_updates",
            "render_adapter_info",
            "render_manifest",
            "render_settings",
        ] {
            assert!(
                shell.contains(function),
                "{function} must be mounted by the shell"
            );
        }
        assert!(
            !shell.contains(concat!("fn ", "placeholder_")),
            "no placeholder may stand in for a real view"
        );
    }

    /// Parses the four numbers of every layout rectangle in a dump.
    fn dump_rects(dump: &str) -> Vec<(f32, f32, f32, f32)> {
        let mut rects = Vec::new();
        for line in dump.lines() {
            let Some(start) = line.find('[') else {
                continue;
            };
            let Some(end) = line.find(']') else {
                continue;
            };
            let numbers: Vec<f32> = line[start + 1..end]
                .split(", ")
                .filter_map(|number| number.parse().ok())
                .collect();
            if numbers.len() == 4 {
                rects.push((numbers[0], numbers[1], numbers[2], numbers[3]));
            }
        }
        rects
    }

    /// A theme message reaches the mirror the window's theme binding reads.
    #[test]
    fn set_theme_reaches_the_theme_mirror() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        send(
            &mounted,
            AppMessage::SetTheme {
                theme: AppTheme::Light,
            },
        );
        mounted.harness.frame();
        assert_eq!(mounted.signals.selected_theme.get(), AppTheme::Light);
        assert_eq!(mounted.state.borrow().selected_theme, AppTheme::Light);
    }

    /// Mounting the dashboard asks for the first installed and update load.
    #[test]
    fn dashboard_requests_its_first_load() {
        let mut mounted = mount(AppState::default());
        let mut started = false;
        for _ in 0..20 {
            mounted.harness.frame();
            let state = mounted.state.borrow();
            if (state.installed_state.loading || state.installed_state.loaded)
                && (state.updates_state.loading || state.updates_state.checked)
            {
                started = true;
                break;
            }
        }
        assert!(
            started,
            "the dashboard must ask for the installed list and updates on first mount"
        );
    }

    /// The shell fills the window and the navigation is a vertical rail.
    ///
    /// This guards the smudge layout defaults: containers are content sized
    /// unless they grow, and a `for_each` slot lays its children out in a row
    /// unless it is told to use a column.
    #[test]
    fn shell_fills_the_window_and_navigation_stays_vertical() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        let dump = mounted.harness.layout_dump();
        let rects = dump_rects(&dump);

        assert!(
            rects.iter().any(|rect| *rect == (0.0, 0.0, 1024.0, 768.0)),
            "the shell must cover the whole window: {dump}"
        );
        assert!(
            rects
                .iter()
                .any(|rect| rect.0 == 0.0 && rect.2 == 200.0 && rect.3 == 768.0),
            "the sidebar must be a 200 pixel full-height rail: {dump}"
        );

        let mut labels = rects
            .iter()
            .filter(|rect| rect.0 == 20.0 && rect.1 >= 66.0)
            .map(|rect| rect.1)
            .collect::<Vec<_>>();
        labels.sort_by(|a, b| a.partial_cmp(b).expect("finite layout values"));
        assert_eq!(labels.len(), 6, "six destinations must be drawn: {dump}");
        assert!(
            labels.windows(2).all(|pair| pair[0] < pair[1]),
            "the destinations must stack downwards: {dump}"
        );
    }

    /// The Browse search input fills the search bar rather than collapsing.
    #[test]
    fn browse_search_input_has_a_width() {
        let mut mounted = mount(AppState::default());
        mounted.harness.frame();
        send(&mounted, AppMessage::SetView { view: View::Browse });
        mounted.harness.frame();
        let dump = mounted.harness.layout_dump();
        let input = dump
            .lines()
            .find(|line| line.contains("TextInput"))
            .expect("the browse page must mount its search input");
        let rect = dump_rects(input).remove(0);
        assert!(
            rect.2 - rect.0 > 300.0,
            "the search input must take the bar's width, got {rect:?}"
        );
    }

    /// A confirmation dialog is centred over the window, as wide as its
    /// content and never wider than the dialog width.
    #[test]
    fn a_dialog_is_centred_and_no_wider_than_its_limit() {
        let mut initial = AppState::default();
        initial.confirm_dialog = Some(ConfirmAction::UpdateAll(PackageMode::User));
        let mut mounted = mount(initial);
        mounted.harness.frame();
        mounted.harness.frame();
        let dump = mounted.harness.layout_dump();
        let card = dump_rects(&dump)
            .into_iter()
            .filter(|rect| {
                let width = rect.2 - rect.0;
                width > 200.0 && width <= overlays::QUESTION_WIDTH + 0.5
            })
            .find(|rect| ((rect.0 + rect.2) / 2.0 - 512.0).abs() < 1.0)
            .expect("a centred confirmation card no wider than the dialog width must be mounted");
        assert!(
            ((card.1 + card.3) / 2.0 - 384.0).abs() < 1.0,
            "the dialog must be centred vertically, got {card:?}"
        );
    }
}
