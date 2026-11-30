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
use smudge::core::reactive::{RwSignal, Set};

use crate::adapters::command::{CommandAdapter, DESCRIBE_ARGS};
use crate::core::adapter::{Adapter, AdapterError, ProgressEvent, progress_key};
use crate::core::package::{InstalledPackage, Package, failure_among};
use crate::core::privilege::PackageMode;
use crate::runtime::tokio_spawn;
use crate::views::manifest::{
    ManifestEditKind, ManifestEditModal, ManifestEntrySnapshot, ManifestStatus,
};

/// Builds the window's root element: the shell with its overlays mounted.
///
/// The shell owns the navigation rail, header and the seven pages. The
/// overlays draw above it in the order [`overlays::overlay_order`] records,
/// and the theme's background color fills the space behind both. Nothing
/// here changes the state; every control sends an [`AppMessage`] through the
/// sender the state carries.
pub fn view(state: &AppState) -> impl smudge::core::element::IntoElement {
    use smudge::prelude::*;

    smudge::core::widget::panel()
        .width(pct(100.0))
        .height(pct(100.0))
        .background(ColorToken("bg"))
        .child(shell::view(state))
        .child(overlays::view(state))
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
    /// as the source did during construction.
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

        for result in crate::adapters::command::load_all() {
            match result {
                Ok(manifest_adapter) => {
                    log::info!("Loaded adapter: {}", manifest_adapter.info().id);
                    register_new(
                        &mut state.adapter_manager,
                        Arc::new(manifest_adapter) as Arc<dyn Adapter>,
                    );
                }
                Err(error) => log::warn!("Failed to load adapter: {error}"),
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
                Err(error) => ManifestStatus::Failed(error),
            };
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
            name,
            warning,
            error,
            adapter,
        } => {
            let _ = (name, warning, error);
            state.adapter_view.installing_plugin = None;
            if let Some(adapter) = adapter {
                register_new(&mut state.adapter_manager, adapter.0);
            }
        }
        AppMessage::PluginRemoved { name, error } => {
            state.adapter_view.removing_plugin = None;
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
        AppMessage::SetView { view } => state.current_view = view,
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
        AppMessage::ManifestChanged => actions::process_manifest_watch(state),
        AppMessage::ReloadManifest => actions::reload_manifest_diff(state),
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
    }
    expire_toasts(state);
}

/// Drop what the render loop no longer needs: children that exited and
/// messages whose five seconds are over.
///
/// The root calls this each render in the source. Keeping it beside `apply`
/// lets the shell and the message pump call the same cleanup without either
/// of them reaching into the state's fields.
pub fn tick(state: &mut AppState) {
    actions::reap_running(state);
    expire_toasts(state);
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
/// Single-package and manifest actions go straight to the T19/T20 handlers.
/// The four batch actions are the ones the source handles as one grouped
/// operation per manager: they set a shared in-flight flag, ask each manager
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

/// Drop toasts whose five seconds have passed.
fn expire_toasts(state: &mut AppState) {
    state
        .toasts
        .retain(|toast| toast.created_at.elapsed() < toast.duration);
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
                name: "demo".into(),
                warning: Some("Added demo, but too old".into()),
                error: None,
                adapter: None,
            },
        );
        assert_eq!(state.toasts.len(), toasts_before_plugin);
        apply(
            &mut state,
            AppMessage::PluginInstalled {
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

        let missing = std::path::PathBuf::from("/does/not/exist/aeris-t25-binary");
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

        let _ = crate::runtime::init();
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
}
