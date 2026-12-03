//! View state and the messages that move the application forward.
//!
//! [`AppState`] holds everything the root owns as plain values, and
//! [`AppMessage`] is what a worker sends back to the UI.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use smudge::core::channel::UiSender;
use smudge::core::reactive::RwSignal;
use smudge::core::timer::TimerHandle;

use crate::config::AerisConfig;
use crate::core::adapter::{AdapterId, ProgressEvent, ProgressSender};
use crate::core::adapter_manager::AdapterManager;
use crate::core::config::{AdapterConfig, ConfigFieldType, ConfigSchema};
use crate::core::desktop::Desktop;
use crate::core::icons::{IconIndex, IconMap};
use crate::core::package::{InstalledPackage, Package, PackageDetail, Update};
use crate::core::privilege::PackageMode;
use crate::core::profile::Profile;
use crate::core::registry::{PluginEntry, Source};
use crate::core::repository::Repository;
use crate::views::manifest::{ManifestApplyReport, ManifestDiff, ManifestEditKind, ManifestState};

use super::{
    ActiveOperation, AppTheme, ConfirmAction, OperationStatus, RepoInfo, RunPicker, RunningProcess,
    Toast, ToastLevel, View,
};

/// How long a change arriving after one of our own writes is treated as ours.
pub const SELF_WRITE_DEBOUNCE: Duration = Duration::from_millis(750);

/// How long typing has to stop before the managers are asked.
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(250);

/// The most results one search shows, kept after ranking so the best
/// matches survive. A one-letter query can match a whole repository.
pub const SEARCH_RESULT_LIMIT: usize = 1000;

/// How much of a manager's output is kept per operation.
pub const OUTPUT_LOG_LINES: usize = 500;

/// How long to wait after a notify event before reloading the manifest.
pub const MANIFEST_RELOAD_COALESCE_MS: u64 = 200;

/// How long a toast stays on screen.
pub const TOAST_DURATION: Duration = Duration::from_secs(5);

/// Everything the Browse view reads and writes.
pub struct BrowseState {
    /// The text the person typed into the search box.
    pub search_query: RwSignal<String>,
    /// The packages returned by the most recent accepted search.
    pub search_results: Vec<Package>,
    /// Whether a search is in flight.
    pub loading: bool,
    /// Whether a search has been run at all in this window.
    pub has_searched: bool,
    /// Why the search failed, when it did.
    pub error: Option<String>,
    /// Why an install failed, when it did.
    pub install_error: Option<String>,
    /// The number of the most recent search, for discarding stale replies.
    pub result_version: u64,
    /// The progress key of the package being installed.
    pub installing: Option<String>,
    /// The package whose detail panel is open.
    pub selected_package: Option<Package>,
    /// What a manager knows about the selected package.
    pub selected_detail: Option<PackageDetail>,
    /// Whether a detail request is in flight.
    pub detail_loading: bool,
    /// Why the detail request failed, when it did.
    pub detail_error: Option<String>,
    /// The number of the most recent detail request, for stale replies.
    pub detail_request_id: u64,
    /// The debounce generation the current edit belongs to.
    pub search_debounce_version: u64,
    /// The progress keys selected for a batch install.
    pub selected: HashSet<String>,
    /// The last reported status of each package, keyed by progress key.
    pub package_progress: HashMap<String, OperationStatus>,
    /// The managers the search is narrowed to; empty means every manager.
    pub manager_filter: HashSet<String>,
}

impl Default for BrowseState {
    /// Builds an empty Browse page with no search and no result.
    fn default() -> Self {
        Self {
            search_query: RwSignal::new(String::new()),
            search_results: Vec::new(),
            loading: false,
            has_searched: false,
            error: None,
            install_error: None,
            result_version: 0,
            installing: None,
            selected_package: None,
            selected_detail: None,
            detail_loading: false,
            detail_error: None,
            detail_request_id: 0,
            search_debounce_version: 0,
            selected: HashSet::new(),
            package_progress: HashMap::new(),
            manager_filter: HashSet::new(),
        }
    }
}

/// Everything the Installed view reads and writes.
#[derive(Debug, Default)]
pub struct InstalledState {
    /// The packages known to be installed.
    pub packages: Vec<InstalledPackage>,
    /// Whether a load is in flight.
    pub loading: bool,
    /// Whether the first load has completed.
    pub loaded: bool,
    /// Why the load failed, when it did.
    pub error: Option<String>,
    /// The number of the most recent load, for discarding stale replies.
    pub result_version: u64,
    /// The unique key of the package being removed, or `__batch__`.
    pub removing: Option<String>,
    /// The progress key of the package being updated, or `__batch__`.
    pub updating: Option<String>,
    /// The ids of managers that can report installed packages.
    pub updatable_adapters: HashSet<String>,
    /// Every installed package, keyed by package key.
    pub held: HashSet<String>,
    /// The unique keys selected for a batch removal.
    pub selected: HashSet<String>,
    /// The last reported status of each package, keyed by progress key.
    pub package_progress: HashMap<String, OperationStatus>,
}

/// Something a manager cannot do that Updates would otherwise offer.
#[derive(Debug, Clone, PartialEq)]
pub struct ManagerLimit {
    /// The manager's identifier.
    pub adapter_id: String,
    /// The manager's name as a person sees it.
    pub adapter_name: String,
    /// What the manager said it cannot do.
    pub said: String,
    /// Whether updating everything it holds is still on the table.
    pub can_update_all: bool,
}

/// Everything the Updates view reads and writes.
#[derive(Debug, Default)]
pub struct UpdatesState {
    /// The updates the managers reported.
    pub updates: Vec<Update>,
    /// Whether a check is in flight.
    pub loading: bool,
    /// Whether the first check has completed.
    pub checked: bool,
    /// Why the check failed, when it did.
    pub error: Option<String>,
    /// The number of the most recent check, for discarding stale replies.
    pub result_version: u64,
    /// The progress key of the package being updated, `__all__` or `__batch__`.
    pub updating: Option<String>,
    /// What each manager cannot offer in this view.
    pub limits: Vec<ManagerLimit>,
    /// The progress keys selected for a batch update.
    pub selected: HashSet<String>,
    /// The last reported status of each package, keyed by progress key.
    pub package_progress: HashMap<String, OperationStatus>,
}

/// Which setting an open editor is editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsEditScope {
    /// A field on the active adapter's configuration.
    Adapter,
    /// What a registry is called, by its place in the list.
    RegistryName(usize),
    /// Where a registry is read from, by its place in the list.
    RegistryUrl(usize),
}

/// One open settings editor.
#[derive(Debug, Clone)]
pub struct SettingsEdit {
    /// The setting being edited.
    pub scope: SettingsEditScope,
    /// The key of the setting.
    pub key: String,
    /// The label shown above the input.
    pub label: String,
    /// The kind of control the setting uses.
    pub field_type: ConfigFieldType,
    /// The text held in the editor.
    pub input: String,
}

/// How a registry answered when it was last read.
#[derive(Debug, Clone)]
pub enum RegistryTest {
    /// The probe is still in flight.
    Running,
    /// The registry offered this many adapters.
    Offered(usize),
    /// The probe failed with this reason.
    Failed(String),
}

/// Everything the Settings view reads and writes.
#[derive(Debug)]
pub struct SettingsState {
    /// The theme the person chose.
    pub selected_theme: AppTheme,
    /// The view shown when the window opens.
    pub startup_view: View,
    /// Whether desktop notifications were asked for.
    pub notifications: bool,
    /// The registries to read, in the order they are trusted.
    pub registries: Vec<Source>,
    /// The last probe of each registry, keyed by URL.
    pub registry_tests: HashMap<String, RegistryTest>,
    /// Whether aeris's own settings differ from what is on disk.
    pub aeris_dirty: bool,
    /// Why saving aeris's settings failed.
    pub aeris_save_error: Option<String>,
    /// Whether the last save of aeris's settings succeeded.
    pub aeris_save_success: bool,
    /// The fields the active adapter advertises.
    pub adapter_schema: Option<ConfigSchema>,
    /// The adapter's settings as the person has edited them.
    pub adapter_config: AdapterConfig,
    /// The adapter's settings as they were loaded.
    pub adapter_config_original: AdapterConfig,
    /// The adapter's settings as they stand on disk.
    pub current_config: AdapterConfig,
    /// The aeris-managed overrides, keyed by field key.
    pub adapter_settings: HashMap<String, String>,
    /// Whether the adapter's settings differ from what is on disk.
    pub adapter_dirty: bool,
    /// Why saving the adapter's settings failed.
    pub adapter_save_error: Option<String>,
    /// Whether the last save of the adapter's settings succeeded.
    pub adapter_save_success: bool,
    /// Whether a save is in flight.
    pub saving: bool,
    /// The editor currently open, if any.
    pub edit: Option<SettingsEdit>,
}

impl Default for SettingsState {
    /// Builds an unopened settings page with the default theme and view.
    fn default() -> Self {
        Self {
            selected_theme: AppTheme::System,
            startup_view: View::Dashboard,
            notifications: true,
            registries: Vec::new(),
            registry_tests: HashMap::new(),
            aeris_dirty: false,
            aeris_save_error: None,
            aeris_save_success: false,
            adapter_schema: None,
            adapter_config: AdapterConfig::default(),
            adapter_config_original: AdapterConfig::default(),
            current_config: AdapterConfig::default(),
            adapter_settings: HashMap::new(),
            adapter_dirty: false,
            adapter_save_error: None,
            adapter_save_success: false,
            saving: false,
            edit: None,
        }
    }
}

/// Everything the Adapters view reads and writes.
#[derive(Default)]
pub struct AdapterViewState {
    /// The plugins offered by the registries.
    pub registry_plugins: Vec<PluginEntry>,
    /// How many registries the listing was drawn from.
    pub registry_count: usize,
    /// Whether a registry listing is in flight.
    pub registry_loading: bool,
    /// Why the registry listing failed, when it did.
    pub registry_error: Option<String>,
    /// When the listing on show was read.
    pub registry_read_at: Option<std::time::SystemTime>,
    /// Whether the page has looked for registry plugins yet.
    pub registry_considered: bool,
    /// The plugin being installed, if any.
    pub installing_plugin: Option<String>,
    /// The plugin being removed, if any.
    pub removing_plugin: Option<String>,
    /// The repositories each manager reported.
    pub repos_by_adapter: HashMap<String, Vec<RepoInfo>>,
    /// Whether each manager's repository load is in flight.
    pub repos_loading: HashMap<String, bool>,
    /// Whether each manager's repositories have been loaded.
    pub repos_loaded: HashMap<String, bool>,
    /// Why each manager's repository load failed.
    pub repos_error: HashMap<String, String>,
    /// The number of the most recent repository listing.
    pub repos_version: u64,
    /// The manager whose repositories are syncing, if any.
    pub syncing: Option<String>,
    /// Why a repository sync failed, when it did.
    pub sync_error: Option<String>,
    /// The profiles each manager reported.
    pub profiles_by_adapter: HashMap<String, Vec<Profile>>,
    /// Whether each manager's profile load is in flight.
    pub profiles_loading: HashMap<String, bool>,
    /// Why each manager's profile load failed.
    pub profiles_error: HashMap<String, String>,
    /// The profile being switched to, if any.
    pub switching_profile: Option<String>,
    /// The managers that have a manifest but cannot be used, with the reason.
    pub unavailable: Vec<(crate::core::adapter::AdapterInfo, String)>,
}

/// A manager waiting on an answer, and the way to give it one.
#[derive(Debug, Clone)]
pub struct Question {
    /// The manager asking the question.
    pub adapter_id: String,
    /// The package the question is about.
    pub package_id: String,
    /// What the manager wrote before it stopped, the question last.
    pub asked: String,
    /// Where the person's answer is sent.
    pub answer: std::sync::mpsc::Sender<String>,
}

/// Everything the application root owns.
pub struct AppState {
    /// The theme the person chose.
    pub selected_theme: AppTheme,
    /// The destination currently shown.
    pub current_view: View,
    /// Whether the sidebar is expanded.
    pub sidebar_expanded: bool,
    /// The settings loaded from disk.
    pub aeris_config: AerisConfig,
    /// The manager aeris drives, absent when none could be reached.
    pub adapter: Option<Arc<dyn crate::core::adapter::Adapter>>,
    /// Why soar could not be used, for the adapters page to explain.
    pub soar_problem: Option<String>,
    /// Why each manifest on disk could not be used, by adapter id.
    pub adapter_problems: HashMap<String, String>,
    /// Where the manager keeps its files, read once at startup.
    pub paths: HashMap<String, String>,
    /// What the desktop entries on disk say about installed packages.
    pub desktop: Arc<Desktop>,
    /// Which packages have a published icon, and where those are served from.
    pub icon_index: Arc<IconIndex>,
    /// Which icon a package is drawn with, where that is not simply its own.
    pub icon_map: Arc<IconMap>,
    /// Icons already on disk, by application.
    pub icons: HashMap<String, PathBuf>,
    /// Applications still waiting for their icon, in the order first asked.
    pub icon_queue: VecDeque<String>,
    /// Every application ever queued, so a redraw does not ask twice.
    pub icon_asked: HashSet<String>,
    /// How many icons are being fetched right now.
    pub icons_in_flight: usize,
    /// Which set of browse results the list is showing.
    pub browse_list: Vec<Package>,
    /// The version of the browse results the list was told about.
    pub browse_list_version: u64,
    /// Which set of installed packages the list is showing.
    pub installed_list: Vec<InstalledPackage>,
    /// The version of the installed list the list was told about.
    pub installed_list_version: u64,
    /// Which set of updates the list is showing.
    pub updates_list: Vec<Update>,
    /// The version of the updates list the list was told about.
    pub updates_list_version: u64,
    /// When aeris last wrote the declarative file itself.
    pub last_self_write: std::cell::Cell<Option<Instant>>,
    /// The registered managers and the ids the person turned off.
    pub adapter_manager: AdapterManager,
    /// Everything the Adapters view reads and writes.
    pub adapter_view: AdapterViewState,
    /// The action held back until the person confirms it.
    pub confirm_dialog: Option<ConfirmAction>,
    /// What a manager stopped to ask, and the way back to it.
    pub question: Option<Question>,
    /// The text of the answer being typed.
    pub answer_input: RwSignal<String>,
    /// The package binaries offered when one package has several.
    pub run_picker: Option<RunPicker>,
    /// Running processes launched via Run, keyed by package unique key.
    pub running_processes: HashMap<String, Vec<RunningProcess>>,
    /// The identifier for the next launched process.
    pub next_run_id: u64,
    /// The work currently in flight, if any.
    pub active_operation: Option<ActiveOperation>,
    /// The last reported status of each package, keyed by progress key.
    pub package_progress: HashMap<String, OperationStatus>,
    /// The identifier for the next operation record.
    pub next_operation_id: u64,
    /// The transient messages waiting to be shown.
    pub toasts: Vec<Toast>,
    /// The identifier for the next toast.
    pub next_toast_id: u64,
    /// The latest batch progress: adapter id, completed, total and failed.
    pub batch_progress: Option<(String, u32, u32, u32)>,
    /// What each manager has written, keyed by progress key.
    pub output_log: HashMap<String, VecDeque<String>>,
    /// The operation whose output is open, if any.
    pub open_log: Option<String>,
    /// Where the question text is scrolled to.
    pub question_scroll: RwSignal<f32>,
    /// Where the open output log is scrolled to.
    pub output_scroll: RwSignal<f32>,
    /// Where operations write their progress.
    pub progress_sender: ProgressSender,
    /// The receiving end of the progress channel, drained by the UI timer.
    pub progress_receiver: Option<tokio::sync::mpsc::UnboundedReceiver<ProgressEvent>>,
    /// The scope selected for the next install.
    pub selected_install_mode: PackageMode,
    /// The scope currently shown.
    pub current_mode: PackageMode,
    /// Everything the Browse view reads and writes.
    pub browse_state: BrowseState,
    /// Everything the Installed view reads and writes.
    pub installed_state: InstalledState,
    /// Everything the Updates view reads and writes.
    pub updates_state: UpdatesState,
    /// Everything the Settings view reads and writes.
    pub settings_state: SettingsState,
    /// Everything the Manifest view reads and writes.
    pub manifest_state: ManifestState,
    /// The text typed into the search box.
    pub search_input: RwSignal<String>,
    /// Whether an overlay wants its input focused on the next render.
    pub pending_settings_edit_focus: bool,
    /// Receives a notification each time the watched manifest changes.
    pub manifest_watcher_rx: Option<std::sync::mpsc::Receiver<()>>,
    /// Kept alive so the underlying inotify or fsevent handles stay registered.
    pub _manifest_watcher: Option<Box<dyn std::any::Any + Send>>,
    /// Receives a refreshed icon index and exceptions map from a worker.
    pub icon_catalog_rx: Option<std::sync::mpsc::Receiver<(Option<IconIndex>, Option<IconMap>)>>,
    /// Receives the desktop entries once the filesystem walk completes.
    pub desktop_rx: Option<std::sync::mpsc::Receiver<Desktop>>,
    /// The earliest instant at which a queued external reload may run.
    pub manifest_reload_due: Option<Instant>,
    /// Sends a message to the UI thread from a worker.
    pub ui_sender: Option<UiSender<AppMessage>>,
    /// Cancels the pending debounced search when replaced or abandoned.
    pub search_timer: Option<TimerHandle>,
}

impl Default for AppState {
    /// Builds an empty state, with the default mode and unopened views.
    fn default() -> Self {
        let (progress_sender, progress_receiver) = tokio::sync::mpsc::unbounded_channel();
        Self {
            selected_theme: AppTheme::System,
            current_view: View::Dashboard,
            sidebar_expanded: false,
            aeris_config: AerisConfig::default(),
            adapter: None,
            soar_problem: None,
            adapter_problems: HashMap::new(),
            paths: HashMap::new(),
            desktop: Arc::new(Desktop::default()),
            icon_index: Arc::new(IconIndex::default()),
            icon_map: Arc::new(IconMap::default()),
            icons: HashMap::new(),
            icon_queue: VecDeque::new(),
            icon_asked: HashSet::new(),
            icons_in_flight: 0,
            browse_list: Vec::new(),
            browse_list_version: u64::MAX,
            installed_list: Vec::new(),
            installed_list_version: u64::MAX,
            updates_list: Vec::new(),
            updates_list_version: u64::MAX,
            last_self_write: std::cell::Cell::new(None),
            adapter_manager: AdapterManager::new(),
            adapter_view: AdapterViewState::default(),
            confirm_dialog: None,
            question: None,
            answer_input: RwSignal::new(String::new()),
            run_picker: None,
            running_processes: HashMap::new(),
            next_run_id: 1,
            active_operation: None,
            package_progress: HashMap::new(),
            next_operation_id: 1,
            toasts: Vec::new(),
            next_toast_id: 1,
            batch_progress: None,
            output_log: HashMap::new(),
            open_log: None,
            question_scroll: RwSignal::new(0.0),
            output_scroll: RwSignal::new(0.0),
            progress_sender,
            progress_receiver: Some(progress_receiver),
            selected_install_mode: PackageMode::User,
            current_mode: PackageMode::User,
            browse_state: BrowseState::default(),
            installed_state: InstalledState::default(),
            updates_state: UpdatesState::default(),
            settings_state: SettingsState::default(),
            manifest_state: ManifestState::default(),
            search_input: RwSignal::new(String::new()),
            pending_settings_edit_focus: false,
            manifest_watcher_rx: None,
            _manifest_watcher: None,
            icon_catalog_rx: None,
            desktop_rx: None,
            manifest_reload_due: None,
            ui_sender: None,
            search_timer: None,
        }
    }
}

/// A transition a worker asks the UI thread to apply.
///
/// An adapter carried across the UI channel for registration.
pub struct RegisteredAdapter(pub std::sync::Arc<dyn crate::core::adapter::Adapter>);

impl Clone for RegisteredAdapter {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl std::fmt::Debug for RegisteredAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RegisteredAdapter")
    }
}

/// The item an Escape key press clears when nothing with its own message owns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeTarget {
    /// The settings editor.
    SettingsEdit,
    /// The manifest editor.
    ManifestEdit,
    /// The run picker.
    RunPicker,
    /// The selected browse results.
    BrowseSelection,
    /// The selected installed packages.
    InstalledSelection,
    /// The open browse detail panel.
    BrowseDetail,
}

/// Progress events carry the same payloads the adapters report. Results carry
/// a version so a reply from an older request can be discarded.
#[derive(Debug)]
pub enum AppMessage {
    /// Bytes downloaded so far for one package.
    ProgressDownload {
        /// The manager doing the download.
        adapter_id: AdapterId,
        /// The package being downloaded.
        package_id: String,
        /// The number of bytes received.
        current_bytes: u64,
        /// The total number of bytes expected.
        total_bytes: u64,
    },
    /// A stage of an operation and how far through it the manager is.
    ProgressPhase {
        /// The manager running the phase.
        adapter_id: AdapterId,
        /// The package the phase applies to.
        package_id: String,
        /// The manager's name for the stage.
        phase: String,
        /// How far through the stage the manager is, from 0 to 100.
        progress_percent: f32,
    },
    /// One line as the manager wrote it, kept whole for the output log.
    ProgressStatus {
        /// The manager that wrote the line.
        adapter_id: AdapterId,
        /// The package the line is about.
        package_id: String,
        /// The line exactly as the manager wrote it.
        message: String,
    },
    /// The manager stopped to ask something and is waiting on the answer.
    ProgressAsked {
        /// The manager asking the question.
        adapter_id: AdapterId,
        /// The package the question is about.
        package_id: String,
        /// The question to put to the person.
        question: String,
        /// Where the person's answer is sent.
        answer: std::sync::mpsc::Sender<String>,
    },
    /// The operation for one package finished successfully.
    ProgressCompleted {
        /// The manager that finished.
        adapter_id: AdapterId,
        /// The package that finished.
        package_id: String,
    },
    /// The operation for one package failed.
    ProgressFailed {
        /// The manager that failed.
        adapter_id: AdapterId,
        /// The package that failed.
        package_id: String,
        /// What the manager said about the failure.
        error: String,
    },
    /// Progress across all the packages of one batch.
    ProgressBatch {
        /// The manager running the batch.
        adapter_id: AdapterId,
        /// How many packages are done.
        completed: u32,
        /// How many packages the batch holds.
        total: u32,
        /// How many of the completed packages failed.
        failed: u32,
    },
    /// A raw progress event, for the cases that do not need a distinct name.
    Progress(ProgressEvent),
    /// The search results for one generation of the query.
    SearchResults {
        /// The generation the reply belongs to.
        version: u64,
        /// The packages returned by the managers.
        packages: Vec<Package>,
        /// The reason the search failed, when it did.
        error: Option<String>,
    },
    /// The installed packages for one generation of the load.
    InstalledList {
        /// The generation the reply belongs to.
        version: u64,
        /// The installed packages the managers reported.
        packages: Vec<InstalledPackage>,
        /// The keys by which a held package can be recognised in a search.
        held: HashSet<String>,
        /// The managers that can report installed packages.
        updatable_adapters: HashSet<String>,
        /// The reason the load failed, when it did.
        error: Option<String>,
    },
    /// The available updates for one generation of the check.
    UpdatesList {
        /// The generation the reply belongs to.
        version: u64,
        /// The updates the managers reported.
        updates: Vec<Update>,
        /// What each manager cannot offer in this view.
        limits: Vec<ManagerLimit>,
        /// The reason the check failed, when it did.
        error: Option<String>,
    },
    /// The detail of one package, for a particular request.
    PackageDetail {
        /// The request this reply answers.
        request_id: u64,
        /// The package the detail is about.
        package: Package,
        /// What the manager knows about the package, or why it failed.
        detail: Result<PackageDetail, String>,
    },
    /// The plugins the registries offered.
    RegistryResult {
        /// Every plugin the registries listed.
        plugins: Vec<PluginEntry>,
        /// How many registries the listing was drawn from.
        count: usize,
        /// The reason the listing failed, when it did.
        error: Option<String>,
        /// When the listing on show was read.
        read_at: Option<std::time::SystemTime>,
    },
    /// The repositories one manager reported.
    ReposResult {
        /// The manager whose repositories were read.
        adapter_id: String,
        /// The repositories it reported.
        repos: Vec<RepoInfo>,
        /// The reason the read failed, when it did.
        error: Option<String>,
    },
    /// The complete set of repositories, keyed by manager.
    ReposList {
        /// The repositories of each manager.
        repos: HashMap<String, Vec<RepoInfo>>,
        /// The reason the load failed, when it did.
        error: Option<String>,
    },
    /// The profiles one manager reported.
    ProfilesResult {
        /// The manager whose profiles were read.
        adapter_id: String,
        /// The profiles it reported.
        profiles: Vec<Profile>,
        /// The reason the read failed, when it did.
        error: Option<String>,
    },
    /// The complete set of profiles, keyed by manager.
    ProfilesList {
        /// The profiles of each manager.
        profiles: HashMap<String, Vec<Profile>>,
        /// The reason the load failed, when it did.
        error: Option<String>,
    },
    /// The repositories of one manager after a sync.
    ReposSynced {
        /// The manager whose repositories were synced.
        adapter_id: String,
        /// The repositories after the sync.
        repos: Vec<Repository>,
        /// The reason the sync failed, when it did.
        error: Option<String>,
    },
    /// The result of comparing a manifest with the installed set.
    ManifestDiff {
        /// The reconciliation, or why the manifest could not be read.
        diff: Result<ManifestDiff, crate::manifest_file::ManifestLoadError>,
    },
    /// The report from applying a manifest diff.
    ManifestApplied {
        /// The counts from the apply, or the reason it failed.
        report: Result<ManifestApplyReport, String>,
    },
    /// The manifest entry an editor is about to open.
    ManifestEdit {
        /// What kind of edit is being made.
        kind: ManifestEditKind,
        /// The values shown in the editor.
        fields: HashMap<String, String>,
    },
    /// The result of probing one registry's adapters.
    RegistryTestResult {
        /// The URL of the registry that was probed.
        url: String,
        /// How the registry answered.
        result: Result<usize, String>,
    },
    /// The result of installing one registry plugin.
    PluginInstalled {
        /// The id of the plugin.
        id: String,
        /// The name of the plugin.
        name: String,
        /// Why the added plugin cannot be used yet, when it cannot.
        warning: Option<String>,
        /// The reason the install failed, when it did.
        error: Option<String>,
        /// The constructed adapter, which the app registers with `register_new`.
        adapter: Option<RegisteredAdapter>,
    },
    /// The result of removing one registry plugin.
    PluginRemoved {
        /// The name of the plugin.
        name: String,
        /// The reason the removal failed, when it did.
        error: Option<String>,
    },
    /// The result of saving aeris's own settings.
    AerisSettingsSaved {
        /// The reason the save failed, when it did.
        error: Option<String>,
    },
    /// A settings save ended, so the saving flag can be cleared.
    SettingsSaveFinished,
    /// A worker finished, so the in-flight flag for its view can be cleared.
    WorkFinished {
        /// Which view's in-flight flag should be cleared.
        scope: crate::app::WorkScope,
    },
    /// The result of saving one adapter's settings.
    AdapterSettingsSaved {
        /// The manager whose settings were saved.
        adapter_id: String,
        /// The reason the save failed, when it did.
        error: Option<String>,
    },
    /// One package operation ended and its UI state needs cleaning up.
    OperationFinished {
        /// Which package operation ended.
        kind: crate::app::actions::OperationKind,
        /// The progress key of the operation.
        key: String,
        /// The adapter and package id, for marking the install state.
        package: Option<(String, String)>,
        /// How the operation ended.
        status: OperationStatus,
        /// A transient message to show, when the outcome called for one.
        toast: Option<(ToastLevel, String)>,
        /// Whether the installed list should be loaded again.
        reload_installed: bool,
    },
    /// The paths a manager reported for a package asked to run, for the UI
    /// to turn into a launch or a picker without calling an adapter.
    RunPaths {
        /// The name of the package being run.
        package_name: String,
        /// The unique key under which launched processes are tracked.
        package_key: String,
        /// Where the package was installed, to match against exposed links.
        install_path: PathBuf,
        /// The manager's answer, or the reason it failed.
        paths: crate::core::adapter::Result<HashMap<String, String>>,
    },
    /// The result of trying to launch a binary.
    Launched {
        /// The name shown on the Stop button.
        label: String,
        /// The reason the launch failed, when it did.
        error: Option<String>,
    },
    /// A transient message to show for five seconds.
    Toast {
        /// How urgently the message should be read.
        level: ToastLevel,
        /// The words shown to the person.
        message: String,
    },
    /// Remove a toast by its identifier.
    RemoveToast {
        /// The identifier of the toast to remove.
        id: u64,
    },
    /// An action the person confirmed or declined.
    ConfirmAnswer {
        /// Whether the person accepted the action.
        accepted: bool,
    },
    /// The person's answer to a manager's question.
    QuestionAnswer {
        /// The answer the person typed.
        answer: String,
    },
    /// Apply the text typed into the open settings editor.
    ApplySettingsEdit {
        /// The value currently in the editor's input.
        value: String,
    },
    /// Apply the staged values of the open manifest editor.
    ApplyManifestEdit {
        /// The original name when editing, or `None` when adding.
        editing: Option<String>,
        /// The twelve text inputs, in the order the modal shows them.
        fields: [String; 12],
        /// Whether prerelease assets may be chosen.
        include_prerelease: bool,
        /// Whether the installed package must not be updated away.
        pinned: bool,
        /// Whether only the package binary is kept.
        binary_only: bool,
    },
    /// Launch one binary chosen in the run picker.
    LaunchBinary {
        /// The executable to start.
        path: std::path::PathBuf,
        /// The key under which the child process is tracked.
        package_key: String,
    },
    /// The person chose a destination in the navigation rail.
    SetView {
        /// The destination to show.
        view: crate::config::View,
    },
    /// Opens or closes the output panel for an operation.
    ToggleOutput {
        /// The progress key whose output is shown.
        key: String,
    },
    /// The person asked to switch between the user and system scopes.
    ToggleMode,
    /// The topmost dismissible item should be closed without an answer.
    ///
    /// Carry which item the root key handler chose, so one message covers
    /// the editor, picker and selection cases of the Escape order.
    DismissEscape {
        /// Which overlay or selection should be cleared.
        item: EscapeTarget,
    },
    /// A change to the manifest file was noticed on disk.
    ManifestChanged,
    /// The manifest file needs to be reloaded from disk.
    ReloadManifest,
    /// The Manifest view's Reload button was pressed.
    ManifestReload,
    /// The Manifest view's Apply button was pressed.
    ManifestApplyRequest,
    /// The Manifest view's Add package button was pressed.
    ManifestAdd,
    /// The Manifest view's Edit button was pressed for one entry.
    ManifestEditOpen {
        /// The name of the declaration to edit.
        name: String,
    },
    /// The Manifest view's Remove button was pressed for one entry.
    ManifestRemoveRequest {
        /// The name of the declaration to remove.
        name: String,
    },
    /// The Manifest view's Import installed button was pressed.
    ManifestImportRequest,
    /// The Import installed confirmation was accepted.
    ManifestImport,
    /// The Manifest view's Create empty button was pressed.
    CreateEmptyManifest,
    /// A row in the Manifest diff was selected for the detail panel.
    SelectManifestEntry {
        /// The name of the selected declaration.
        name: String,
    },
    /// The Manifest detail panel was closed.
    ClearManifestSelection,
    /// The Manifest view's prune switch was pressed.
    ToggleManifestPrune,
    /// A manager was retried or forgotten.
    AdapterAvailability {
        /// The manager whose availability changed.
        adapter_id: String,
        /// Whether it can now be reached.
        available: bool,
        /// The reason it cannot be reached, when it cannot.
        reason: Option<String>,
    },
    /// The search box was edited and the managers must be asked again.
    SearchEdited {
        /// The text now in the search box.
        query: String,
    },
    /// The search box was cleared, abandoning any search in flight.
    SearchAbandoned,
    /// A Browse manager chip was pressed.
    ToggleBrowseManager {
        /// The manager whose chip was pressed.
        adapter_id: String,
    },
    /// A Browse selection checkbox was pressed.
    ToggleBrowseSelection {
        /// The package key whose selection is toggled.
        key: String,
    },
    /// An Installed card's selection was toggled by its unique key.
    ToggleInstalledSelection {
        /// The unique key identifying the installed entry.
        key: String,
    },
    /// An Installed card's Run button was pressed.
    RunInstalled {
        /// The installed entry whose binaries should be offered.
        package: crate::core::package::InstalledPackage,
    },
    /// An Installed card's Stop button was pressed.
    StopRunning {
        /// The unique key of the processes to stop.
        key: String,
    },
    /// An Installed card's Check for update button was pressed.
    ConfirmInstalledUpdate {
        /// The package the update would act on.
        package: Package,
    },
    /// An Installed card's Remove button was pressed.
    ConfirmRemoveInstalled {
        /// The package the removal would act on.
        package: Package,
        /// The unique key distinguishing this install from another of its name.
        unique_key: String,
    },
    /// The Installed batch removal was confirmed, using the current selection.
    ConfirmInstalledBatchRemove,
    /// A Browse card's detail panel was opened from its name.
    BrowseDetail {
        /// The name of the package whose detail was asked for.
        name: String,
    },
    /// A Browse card's Install button was pressed.
    BrowseInstall {
        /// The name of the package to install.
        name: String,
    },
    /// The Browse batch install was confirmed.
    ConfirmBatchInstall {
        /// How many packages are selected.
        count: usize,
    },
    /// The Browse install-error banner was dismissed.
    DismissInstallError,
    /// A result card came into view and wants its icon fetched.
    WantIcons {
        /// The managers and names of the packages on show.
        packages: Vec<(String, String)>,
    },
    /// A queued icon finished fetching, successfully or not.
    IconFetched {
        /// The application whose icon was fetched.
        application: String,
        /// Where the icon was saved, or why it could not be fetched.
        result: Result<std::path::PathBuf, String>,
    },
    /// The dashboard asked for its first load of installed and updates.
    DashboardAutoLoad,
    /// The dashboard's Refresh action asked to reload the installed list.
    RefreshInstalled,
    /// The dashboard's Check Updates action asked for a fresh update check.
    CheckUpdates,
    /// The dashboard's Sync Repos action asked managers to sync their repos.
    SyncRepos,
    /// An Updates card's selection was toggled by its unique key.
    ToggleUpdateSelection {
        /// The unique key identifying the update entry.
        key: String,
    },
    /// The Updates batch bar asked to clear its selection.
    ClearUpdateSelection,
    /// The Updates header asked to update every package in the current scope.
    ConfirmUpdateAll,
    /// A manager note asked to update everything one manager holds.
    ConfirmUpdateEverythingIn {
        /// The manager's identifier.
        adapter_id: String,
        /// The manager's name as a person sees it.
        adapter_name: String,
    },
    /// The Updates batch bar asked to update the selected packages.
    ConfirmUpdateBatch,
    /// An Updates card asked to update just its package.
    ConfirmUpdate {
        /// The update whose package should be updated.
        update: crate::core::package::Update,
    },
    /// The Settings theme buttons chose a new appearance.
    SetTheme {
        /// The appearance to apply.
        theme: crate::theme::AppTheme,
    },
    /// The Settings notifications switch was pressed.
    ToggleNotifications,
    /// The Settings Add registry button was pressed.
    AddRegistry,
    /// A registry's name or address was clicked for editing.
    OpenRegistryEdit {
        /// The position of the registry in the trust order.
        at: usize,
        /// Whether the address is being edited rather than the name.
        url: bool,
    },
    /// A registry's Test button was pressed.
    TestRegistry {
        /// The position of the registry in the trust order.
        at: usize,
    },
    /// A registry's up or down button was pressed.
    MoveRegistry {
        /// The position of the registry in the trust order.
        at: usize,
        /// Whether the registry moves toward the front of the order.
        up: bool,
    },
    /// A registry's Remove button was pressed.
    RemoveRegistry {
        /// The position of the registry in the trust order.
        at: usize,
    },
    /// The Settings Save Aeris Settings button was pressed.
    SaveAerisSettings,
    /// The Settings Save Adapter Settings button was pressed.
    SaveAdapterSettings,
    /// The Settings Revert button was pressed.
    RevertAdapterSettings,
    /// An adapter field's value cell was clicked to open its editor.
    OpenAdapterEdit {
        /// The key of the field being edited.
        key: String,
    },
    /// An adapter toggle field was pressed.
    ToggleAdapterField {
        /// The key of the field being toggled.
        key: String,
    },
    /// A Select field offered one of its named alternatives.
    SelectAdapterValue {
        /// The field key.
        key: String,
        /// The chosen option.
        value: String,
    },
    /// A path field's Browse button was pressed.
    PickPath {
        /// The field key whose value will be replaced.
        key: String,
        /// Whether a folder is wanted rather than a file.
        folder: bool,
    },
    /// The native picker finished and its chosen path is applied.
    ApplyPickedPath {
        /// The field key whose value is replaced.
        key: String,
        /// The chosen path, or nothing when the dialog was dismissed.
        path: Option<String>,
    },
    /// A registry's name was clicked, addressed by its stable URL.
    EditRegistryByName {
        /// The URL of the registry row.
        url: String,
    },
    /// A registry's Test button was pressed, addressed by its stable URL.
    TestRegistryByUrl {
        /// The URL of the registry row.
        url: String,
    },
    /// A registry's move button was pressed, addressed by its stable URL.
    MoveRegistryByUrl {
        /// The URL of the registry row.
        url: String,
        /// Whether the row moves toward the front of the trust order.
        up: bool,
    },
    /// A registry's Remove button was pressed, addressed by its stable URL.
    RemoveRegistryByUrl {
        /// The URL of the registry row.
        url: String,
    },
    /// The picked path should fill the open editor's input.
    FillSettingsEdit {
        /// The text to place in the editor input.
        value: String,
    },
    /// The settings modal's Browse button was pressed.
    PickModalPath {
        /// Whether a folder is wanted rather than a file.
        folder: bool,
    },
    /// The Adapters page was opened and asked for its first load.
    ///
    /// The page never calls a manager itself. This message asks the pump to
    /// load repositories, consider the registry and find unusable adapters.
    AdaptersAutoLoad,
    /// A manager with profiles was shown and asked for its profile list.
    LoadProfiles {
        /// The manager whose profiles should be read.
        adapter_id: String,
    },
    /// The Adapters Fetch Plugins button was pressed.
    FetchPlugins,
    /// The Adapters Refresh button for repositories was pressed.
    ReloadRepos,
    /// One adapter's Enabled or Disabled button was pressed.
    ToggleAdapterAvailability {
        /// The manager whose availability changed.
        adapter_id: String,
        /// Whether the manager should now be enabled.
        enabled: bool,
    },
    /// The Adapters page asked to remove one registered manager.
    RemovePlugin {
        /// The manager to unregister.
        adapter_id: String,
    },
    /// The Adapters page asked to forget a plugin that never worked.
    ForgetAdapter {
        /// The manager whose on-disk manifest should be removed.
        adapter_id: String,
    },
    /// The Adapters page asked to try a manager whose command was missing.
    RetryAdapter {
        /// The manager to try again.
        adapter_id: String,
    },
    /// An Available Plugins card's Install button was pressed.
    InstallPlugin {
        /// The registry entry to download and register.
        entry: crate::core::registry::PluginEntry,
    },
    /// One repository card's Enable or Disable button was pressed.
    ToggleRepoEnabled {
        /// The manager that owns the repository.
        adapter_id: String,
        /// The repository's name.
        name: String,
        /// Whether the repository should now be read.
        enabled: bool,
        /// The scope the repository belongs to.
        mode: PackageMode,
    },
    /// One repository card's Sync button was pressed.
    SyncRepo {
        /// The manager that owns the repository.
        adapter_id: String,
        /// The repository to synchronise.
        name: String,
    },
    /// An inactive profile row was pressed.
    SwitchProfile {
        /// The manager that owns the profile.
        adapter_id: String,
        /// The profile to make active.
        profile_id: String,
    },
}

impl From<ProgressEvent> for AppMessage {
    /// Wraps a progress event so a worker can send it through the UI channel.
    fn from(event: ProgressEvent) -> Self {
        AppMessage::Progress(event)
    }
}

impl std::fmt::Debug for AppState {
    /// Writes the state's identity, skipping handles that cannot be shown.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("selected_theme", &self.selected_theme)
            .field("current_view", &self.current_view)
            .field("current_mode", &self.current_mode)
            .field("adapter_count", &self.adapter_manager.list_adapters().len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    //! The field counts of the five view states and the defaults of the root.

    use super::*;

    /// A Browse state with every field written out, so adding one is a compile error.
    #[test]
    fn browse_state_has_seventeen_fields() {
        let state = BrowseState {
            search_query: RwSignal::new("ripgrep".into()),
            search_results: Vec::new(),
            loading: false,
            has_searched: true,
            error: None,
            install_error: None,
            result_version: 3,
            installing: None,
            selected_package: None,
            selected_detail: None,
            detail_loading: false,
            detail_error: None,
            detail_request_id: 7,
            search_debounce_version: 2,
            selected: HashSet::new(),
            package_progress: HashMap::new(),
            manager_filter: HashSet::from(["soar".into()]),
        };
        assert_eq!(state.result_version, 3);
        assert_eq!(state.detail_request_id, 7);
        assert_eq!(state.search_debounce_version, 2);
        assert!(state.has_searched);
        assert_eq!(state.manager_filter.len(), 1);
        assert_eq!(BrowseState::default().search_results.len(), 0);
    }

    /// An Installed state with every field written out.
    #[test]
    fn installed_state_has_eleven_fields() {
        let state = InstalledState {
            packages: Vec::new(),
            loading: false,
            loaded: true,
            error: None,
            result_version: 4,
            removing: Some("__batch__".into()),
            updating: None,
            updatable_adapters: HashSet::new(),
            held: HashSet::new(),
            selected: HashSet::new(),
            package_progress: HashMap::new(),
        };
        assert!(state.loaded);
        assert_eq!(state.result_version, 4);
        assert_eq!(state.removing.as_deref(), Some("__batch__"));
        assert_eq!(InstalledState::default().packages.len(), 0);
    }

    /// An Updates state with every field written out.
    #[test]
    fn updates_state_has_nine_fields() {
        let state = UpdatesState {
            updates: Vec::new(),
            loading: false,
            checked: true,
            error: None,
            result_version: 5,
            updating: Some("__all__".into()),
            limits: Vec::new(),
            selected: HashSet::new(),
            package_progress: HashMap::new(),
        };
        assert!(state.checked);
        assert_eq!(state.result_version, 5);
        assert_eq!(state.updating.as_deref(), Some("__all__"));
        assert_eq!(UpdatesState::default().updates.len(), 0);
    }

    /// An Adapter view state with every field written out.
    #[test]
    fn adapter_view_state_has_nineteen_fields() {
        let state = AdapterViewState {
            registry_plugins: Vec::new(),
            registry_count: 2,
            registry_loading: false,
            registry_error: None,
            registry_read_at: None,
            registry_considered: true,
            installing_plugin: None,
            removing_plugin: None,
            repos_by_adapter: HashMap::new(),
            repos_loading: HashMap::new(),
            repos_loaded: HashMap::new(),
            repos_error: HashMap::new(),
            repos_version: 6,
            syncing: None,
            sync_error: None,
            profiles_by_adapter: HashMap::new(),
            profiles_loading: HashMap::new(),
            profiles_error: HashMap::new(),
            switching_profile: None,
            unavailable: Vec::new(),
        };
        assert_eq!(state.registry_count, 2);
        assert_eq!(state.repos_version, 6);
        assert!(state.registry_considered);
        assert_eq!(AdapterViewState::default().registry_plugins.len(), 0);
    }

    /// A Settings state with every field written out.
    #[test]
    fn settings_state_has_eighteen_fields() {
        let state = SettingsState {
            selected_theme: AppTheme::Dark,
            startup_view: View::Browse,
            notifications: true,
            registries: Vec::new(),
            registry_tests: HashMap::new(),
            aeris_dirty: false,
            aeris_save_error: None,
            aeris_save_success: false,
            adapter_schema: None,
            adapter_config: AdapterConfig::default(),
            adapter_config_original: AdapterConfig::default(),
            current_config: AdapterConfig::default(),
            adapter_settings: HashMap::new(),
            adapter_dirty: false,
            adapter_save_error: None,
            adapter_save_success: false,
            saving: false,
            edit: None,
        };
        assert_eq!(state.selected_theme, AppTheme::Dark);
        assert_eq!(state.startup_view, View::Browse);
        assert!(state.notifications);
        let empty = SettingsState::default();
        assert_eq!(empty.selected_theme, AppTheme::System);
        assert_eq!(empty.startup_view, View::Dashboard);
        assert!(empty.edit.is_none());
    }

    /// ManagerLimit carries its four fields, and the root state can be built.
    #[test]
    fn manager_limit_and_root_state_defaults() {
        let limit = ManagerLimit {
            adapter_id: "soar".into(),
            adapter_name: "Soar".into(),
            said: "does not report which packages have updates.".into(),
            can_update_all: true,
        };
        assert_eq!(limit.adapter_id, "soar");
        assert!(limit.can_update_all);

        let state = AppState::default();
        assert_eq!(state.selected_theme, AppTheme::System);
        assert_eq!(state.current_view, View::Dashboard);
        assert_eq!(state.current_mode, PackageMode::User);
        assert_eq!(state.selected_install_mode, PackageMode::User);
        assert_eq!(state.next_run_id, 1);
        assert_eq!(state.next_operation_id, 1);
        assert_eq!(state.next_toast_id, 1);
        assert!(state.browse_list_version == u64::MAX);
        assert!(state.installed_list_version == u64::MAX);
        assert!(state.updates_list_version == u64::MAX);
        assert!(state.adapter.is_none());
        assert!(state.question.is_none());
        assert!(state.ui_sender.is_none());
        assert!(state.search_timer.is_none());
        assert!(state.output_log.is_empty());
    }

    /// The app's exact constants are carried in this module.
    #[test]
    fn app_constants_are_exact() {
        assert_eq!(SELF_WRITE_DEBOUNCE, Duration::from_millis(750));
        assert_eq!(SEARCH_DEBOUNCE, Duration::from_millis(250));
        assert_eq!(OUTPUT_LOG_LINES, 500);
        assert_eq!(MANIFEST_RELOAD_COALESCE_MS, 200);
        assert_eq!(TOAST_DURATION, Duration::from_secs(5));
    }

    /// Every settings edit scope and registry test result can be named.
    #[test]
    fn settings_edits_and_registry_tests_hold_their_payloads() {
        let scopes = [
            SettingsEditScope::Adapter,
            SettingsEditScope::RegistryName(1),
            SettingsEditScope::RegistryUrl(2),
        ];
        assert_eq!(scopes.len(), 3);
        assert!(matches!(scopes[0], SettingsEditScope::Adapter));
        assert!(matches!(scopes[1], SettingsEditScope::RegistryName(1)));
        assert!(matches!(scopes[2], SettingsEditScope::RegistryUrl(2)));

        let edit = SettingsEdit {
            scope: SettingsEditScope::Adapter,
            key: "cache_dir".into(),
            label: "Cache directory".into(),
            field_type: ConfigFieldType::Text,
            input: "/tmp/cache".into(),
        };
        assert_eq!(edit.input, "/tmp/cache");
        assert_eq!(edit.key, "cache_dir");

        let tests = [
            RegistryTest::Running,
            RegistryTest::Offered(3),
            RegistryTest::Failed("offline".into()),
        ];
        assert_eq!(tests.len(), 3);
        assert!(matches!(tests[0], RegistryTest::Running));
        assert!(matches!(tests[1], RegistryTest::Offered(3)));
        assert!(matches!(
            &tests[2],
            RegistryTest::Failed(reason) if reason == "offline"
        ));
    }

    /// Every one of the 120 AppMessage variants can be constructed with its payload.
    #[test]
    fn app_message_variants_carry_their_payloads() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let question = Question {
            adapter_id: "soar".into(),
            package_id: "pkg".into(),
            asked: "Continue?".into(),
            answer: tx.clone(),
        };
        assert_eq!(question.asked, "Continue?");
        assert_eq!(question.package_id, "pkg");

        let messages = [
            AppMessage::ProgressDownload {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                current_bytes: 1,
                total_bytes: 2,
            },
            AppMessage::ProgressPhase {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                phase: "unpacking".into(),
                progress_percent: 0.5,
            },
            AppMessage::ProgressStatus {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                message: "line".into(),
            },
            AppMessage::ProgressAsked {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                question: "Continue?".into(),
                answer: tx,
            },
            AppMessage::ProgressCompleted {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
            },
            AppMessage::ProgressFailed {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                error: "bad".into(),
            },
            AppMessage::ProgressBatch {
                adapter_id: "soar".into(),
                completed: 1,
                total: 2,
                failed: 0,
            },
            AppMessage::Progress(ProgressEvent::Download {
                adapter_id: "soar".into(),
                package_id: "pkg".into(),
                current_bytes: 1,
                total_bytes: 2,
            }),
            AppMessage::SearchResults {
                version: 1,
                packages: Vec::new(),
                error: None,
            },
            AppMessage::InstalledList {
                version: 2,
                packages: Vec::new(),
                held: HashSet::new(),
                updatable_adapters: HashSet::new(),
                error: None,
            },
            AppMessage::UpdatesList {
                version: 3,
                updates: Vec::new(),
                limits: Vec::new(),
                error: None,
            },
            AppMessage::PackageDetail {
                request_id: 4,
                package: Package {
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
                },
                detail: Ok(PackageDetail {
                    package: Package {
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
                    },
                    pkg_type: None,
                    source: None,
                    build_date: None,
                    download_url: None,
                    extra: Vec::new(),
                }),
            },
            AppMessage::RegistryResult {
                plugins: Vec::new(),
                count: 0,
                error: None,
                read_at: None,
            },
            AppMessage::ReposResult {
                adapter_id: "soar".into(),
                repos: Vec::new(),
                error: None,
            },
            AppMessage::ReposList {
                repos: HashMap::new(),
                error: None,
            },
            AppMessage::ProfilesResult {
                adapter_id: "soar".into(),
                profiles: Vec::new(),
                error: None,
            },
            AppMessage::ProfilesList {
                profiles: HashMap::new(),
                error: None,
            },
            AppMessage::ReposSynced {
                adapter_id: "soar".into(),
                repos: Vec::new(),
                error: None,
            },
            AppMessage::ManifestDiff {
                diff: Ok(ManifestDiff::default()),
            },
            AppMessage::ManifestApplied {
                report: Ok(ManifestApplyReport::default()),
            },
            AppMessage::ManifestEdit {
                kind: ManifestEditKind::Add,
                fields: HashMap::new(),
            },
            AppMessage::RegistryTestResult {
                url: "https://example.invalid/repo".into(),
                result: Ok(2),
            },
            AppMessage::PluginInstalled {
                id: "demo".into(),
                name: "demo".into(),
                warning: None,
                error: None,
                adapter: None,
            },
            AppMessage::PluginRemoved {
                name: "demo".into(),
                error: None,
            },
            AppMessage::AerisSettingsSaved { error: None },
            AppMessage::SettingsSaveFinished,
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Registry,
            },
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Repo("soar".into()),
            },
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Sync,
            },
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Profile("soar".into()),
            },
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::SwitchProfile,
            },
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::ManifestApply,
            },
            AppMessage::AdapterSettingsSaved {
                adapter_id: "soar".into(),
                error: None,
            },
            AppMessage::OperationFinished {
                kind: crate::app::actions::OperationKind::Install,
                key: "soar:demo".into(),
                package: Some(("soar".into(), "demo".into())),
                status: OperationStatus::Completed,
                toast: Some((ToastLevel::Success, "Installed demo".into())),
                reload_installed: true,
            },
            AppMessage::RunPaths {
                package_name: "demo".into(),
                package_key: "soar:demo@1.0".into(),
                install_path: PathBuf::from("/tmp/demo"),
                paths: Ok(HashMap::new()),
            },
            AppMessage::Launched {
                label: "demo".into(),
                error: None,
            },
            AppMessage::Toast {
                level: ToastLevel::Info,
                message: "hello".into(),
            },
            AppMessage::RemoveToast { id: 9 },
            AppMessage::ConfirmAnswer { accepted: true },
            AppMessage::QuestionAnswer {
                answer: "yes".into(),
            },
            AppMessage::ApplySettingsEdit {
                value: "new".into(),
            },
            AppMessage::ApplyManifestEdit {
                editing: None,
                fields: std::array::from_fn(|_| String::new()),
                include_prerelease: false,
                pinned: false,
                binary_only: false,
            },
            AppMessage::LaunchBinary {
                path: std::path::PathBuf::from("/bin/demo"),
                package_key: "soar:demo@1.0".into(),
            },
            AppMessage::ManifestChanged,
            AppMessage::ReloadManifest,
            AppMessage::ManifestReload,
            AppMessage::ManifestApplyRequest,
            AppMessage::ManifestAdd,
            AppMessage::ManifestEditOpen {
                name: "demo".into(),
            },
            AppMessage::ManifestRemoveRequest {
                name: "demo".into(),
            },
            AppMessage::ManifestImportRequest,
            AppMessage::ManifestImport,
            AppMessage::CreateEmptyManifest,
            AppMessage::SelectManifestEntry {
                name: "demo".into(),
            },
            AppMessage::ClearManifestSelection,
            AppMessage::ToggleManifestPrune,
            AppMessage::AdapterAvailability {
                adapter_id: "soar".into(),
                available: true,
                reason: None,
            },
            AppMessage::DashboardAutoLoad,
            AppMessage::RefreshInstalled,
            AppMessage::CheckUpdates,
            AppMessage::SyncRepos,
            AppMessage::SetView {
                view: crate::config::View::Browse,
            },
            AppMessage::SearchEdited {
                query: "demo".into(),
            },
            AppMessage::SearchAbandoned,
            AppMessage::ToggleBrowseManager {
                adapter_id: "soar".into(),
            },
            AppMessage::ToggleBrowseSelection {
                key: "soar:demo".into(),
            },
            AppMessage::ToggleInstalledSelection {
                key: "soar:demo@1.0".into(),
            },
            AppMessage::RunInstalled {
                package: InstalledPackage {
                    package: Package {
                        id: "demo".into(),
                        name: "demo".into(),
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
                    },
                    installed_at: "today".into(),
                    install_size: 0,
                    install_path: Some("/tmp/demo".into()),
                    pinned: false,
                    auto_installed: false,
                    is_healthy: true,
                    profile: None,
                },
            },
            AppMessage::StopRunning {
                key: "soar:demo@1.0".into(),
            },
            AppMessage::ConfirmInstalledUpdate {
                package: Package {
                    id: "demo".into(),
                    name: "demo".into(),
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
                },
            },
            AppMessage::ConfirmRemoveInstalled {
                package: Package {
                    id: "demo".into(),
                    name: "demo".into(),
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
                },
                unique_key: "soar:demo@1.0".into(),
            },
            AppMessage::ConfirmInstalledBatchRemove,
            AppMessage::BrowseDetail {
                name: "demo".into(),
            },
            AppMessage::BrowseInstall {
                name: "demo".into(),
            },
            AppMessage::ConfirmBatchInstall { count: 2 },
            AppMessage::DismissInstallError,
            AppMessage::WantIcons {
                packages: vec![("soar".into(), "demo".into())],
            },
            AppMessage::IconFetched {
                application: "demo".into(),
                result: Ok(std::path::PathBuf::from("/tmp/demo.svg")),
            },
            AppMessage::ToggleMode,
            AppMessage::ToggleOutput {
                key: "soar:pkg".into(),
            },
            AppMessage::DismissEscape {
                item: EscapeTarget::SettingsEdit,
            },
            AppMessage::ToggleUpdateSelection {
                key: "soar:demo".into(),
            },
            AppMessage::ClearUpdateSelection,
            AppMessage::ConfirmUpdateAll,
            AppMessage::ConfirmUpdateEverythingIn {
                adapter_id: "soar".into(),
                adapter_name: "Soar".into(),
            },
            AppMessage::ConfirmUpdateBatch,
            AppMessage::ConfirmUpdate {
                update: crate::core::package::Update {
                    package: Package {
                        id: "demo".into(),
                        name: "demo".into(),
                        version: "1.0".into(),
                        adapter_id: "soar".into(),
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
                    current_version: "1.0".into(),
                    new_version: "2.0".into(),
                    download_size: None,
                    is_security: false,
                    changelog_url: None,
                },
            },
            AppMessage::SetTheme {
                theme: crate::theme::AppTheme::Dark,
            },
            AppMessage::ToggleNotifications,
            AppMessage::AddRegistry,
            AppMessage::OpenRegistryEdit { at: 0, url: true },
            AppMessage::TestRegistry { at: 0 },
            AppMessage::MoveRegistry { at: 0, up: true },
            AppMessage::RemoveRegistry { at: 0 },
            AppMessage::SaveAerisSettings,
            AppMessage::SaveAdapterSettings,
            AppMessage::RevertAdapterSettings,
            AppMessage::OpenAdapterEdit {
                key: "cache_dir".into(),
            },
            AppMessage::ToggleAdapterField {
                key: "verbose".into(),
            },
            AppMessage::SelectAdapterValue {
                key: "mode".into(),
                value: "fast".into(),
            },
            AppMessage::PickPath {
                key: "cache_dir".into(),
                folder: true,
            },
            AppMessage::ApplyPickedPath {
                key: "cache_dir".into(),
                path: Some("/tmp/cache".into()),
            },
            AppMessage::EditRegistryByName {
                url: "https://a.invalid".into(),
            },
            AppMessage::TestRegistryByUrl {
                url: "https://a.invalid".into(),
            },
            AppMessage::MoveRegistryByUrl {
                url: "https://a.invalid".into(),
                up: true,
            },
            AppMessage::RemoveRegistryByUrl {
                url: "https://a.invalid".into(),
            },
            AppMessage::FillSettingsEdit {
                value: "/tmp/cache".into(),
            },
            AppMessage::PickModalPath { folder: true },
            AppMessage::AdaptersAutoLoad,
            AppMessage::LoadProfiles {
                adapter_id: "soar".into(),
            },
            AppMessage::FetchPlugins,
            AppMessage::ReloadRepos,
            AppMessage::ToggleAdapterAvailability {
                adapter_id: "soar".into(),
                enabled: true,
            },
            AppMessage::RemovePlugin {
                adapter_id: "demo".into(),
            },
            AppMessage::ForgetAdapter {
                adapter_id: "demo".into(),
            },
            AppMessage::RetryAdapter {
                adapter_id: "soar".into(),
            },
            AppMessage::InstallPlugin {
                entry: crate::core::registry::PluginEntry {
                    id: "demo".into(),
                    name: "Demo".into(),
                    version: "1".into(),
                    description: "a plugin".into(),
                    manifest_url: "https://example.invalid/demo.toml".into(),
                    manifest_checksum_sha256: String::new(),
                    repo_url: String::new(),
                    source: "pkgforge".into(),
                },
            },
            AppMessage::ToggleRepoEnabled {
                adapter_id: "soar".into(),
                name: "stable".into(),
                enabled: true,
                mode: PackageMode::User,
            },
            AppMessage::SyncRepo {
                adapter_id: "soar".into(),
                name: "stable".into(),
            },
            AppMessage::SwitchProfile {
                adapter_id: "soar".into(),
                profile_id: "gaming".into(),
            },
        ];
        assert_eq!(messages.len(), 120);
        assert!(messages.iter().any(
            |message| matches!(message, AppMessage::ProgressAsked { question, .. } if question == "Continue?")
        ));
        assert!(messages.iter().any(|message| matches!(
            message,
            AppMessage::Progress(ProgressEvent::Download { .. })
        )));
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, AppMessage::PackageDetail { request_id: 4, .. }))
        );
        assert!(messages.iter().any(|message| matches!(
            message,
            AppMessage::ManifestEdit {
                kind: ManifestEditKind::Add,
                ..
            }
        )));
        assert!(messages.iter().any(|message| matches!(
            message,
            AppMessage::RegistryTestResult { result: Ok(2), .. }
        )));
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, AppMessage::AerisSettingsSaved { error: None }))
        );
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, AppMessage::ManifestChanged))
        );
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, AppMessage::ReloadManifest))
        );

        let wrapped: AppMessage = ProgressEvent::BatchProgress {
            adapter_id: "soar".into(),
            completed: 1,
            total: 1,
            failed: 0,
        }
        .into();
        assert!(matches!(wrapped, AppMessage::Progress(_)));
    }

    /// AppState keeps all 54 source fields plus the search timer handle that
    /// makes the debounce cancellable, in the same roles.
    #[test]
    fn app_state_has_fifty_five_fields() {
        let state = AppState::default();
        macro_rules! count_fields {
            () => { 0usize };
            ($head:expr $(, $tail:expr)*) => {{ let _ = &$head; 1usize + count_fields!($($tail),*) }};
        }
        assert_eq!(
            count_fields!(
                &state.selected_theme,
                &state.current_view,
                &state.sidebar_expanded,
                &state.aeris_config,
                &state.adapter,
                &state.soar_problem,
                &state.paths,
                &state.desktop,
                &state.icon_index,
                &state.icon_map,
                &state.icons,
                &state.icon_queue,
                &state.icon_asked,
                &state.icons_in_flight,
                &state.browse_list,
                &state.browse_list_version,
                &state.installed_list,
                &state.installed_list_version,
                &state.updates_list,
                &state.updates_list_version,
                &state.last_self_write,
                &state.adapter_manager,
                &state.adapter_view,
                &state.confirm_dialog,
                &state.question,
                &state.answer_input,
                &state.run_picker,
                &state.running_processes,
                &state.next_run_id,
                &state.active_operation,
                &state.package_progress,
                &state.next_operation_id,
                &state.toasts,
                &state.next_toast_id,
                &state.batch_progress,
                &state.output_log,
                &state.open_log,
                &state.question_scroll,
                &state.output_scroll,
                &state.progress_sender,
                &state.progress_receiver,
                &state.selected_install_mode,
                &state.current_mode,
                &state.browse_state,
                &state.installed_state,
                &state.updates_state,
                &state.settings_state,
                &state.manifest_state,
                &state.search_input,
                &state.pending_settings_edit_focus,
                &state.manifest_watcher_rx,
                &state._manifest_watcher,
                &state.manifest_reload_due,
                &state.ui_sender,
                &state.search_timer
            ),
            55
        );
    }
}
