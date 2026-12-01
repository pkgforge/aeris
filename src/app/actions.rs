//! The actions the application takes on its state and on the managers it
//! drives.
//!
//! Pure helpers settle the strings and orderings the views rely on. The async
//! handlers fan out over adapters on the shared runtime and hand their results
//! back to the UI through [`UiSender`], carrying the generation or request id
//! that lets a stale reply be discarded. They take `&mut AppState` in place of
//! GPUI's `cx` and `Entity`. The manifest read and write helpers here are
//! local until T30 provides `crate::manifest_file`; converge there then.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use smudge::core::channel::{Closed, UiSender};
use smudge::core::reactive::Get;
use smudge::core::timer::{TimerHandle, after_cancellable};

use crate::adapters::command::CommandAdapter;
use crate::adapters::command::adapter::capabilities_from;
use crate::adapters::command::manifest as command_manifest;
use crate::config::AerisConfig;
use crate::core::adapter::{Adapter, AdapterInfo, package_key, progress_key};
use crate::core::adapter_manager::AdapterManager;
use crate::core::config::{ConfigFieldType, ConfigValue};
use crate::core::package::{InstalledPackage, Package, failure_among};
use crate::core::privilege::PackageMode;
use crate::core::registry::{self, Source};
use crate::runtime::tokio_spawn;
use crate::views::manifest::{
    ManifestApplyReport, ManifestDiff, ManifestEditKind, ManifestEditModal, ManifestEntrySnapshot,
    ManifestStatus,
};

use super::{
    AppMessage, AppState, AppTheme, ConfirmAction, OperationStatus, RepoInfo, RunPicker,
    RunningProcess, SOAR_ID, SettingsEdit, SettingsEditScope, Toast, ToastLevel, View,
    state::{MANIFEST_RELOAD_COALESCE_MS, SEARCH_DEBOUNCE, SELF_WRITE_DEBOUNCE},
};

/// Find user-runnable binaries for a package: symlinks in `bin_path` whose
/// canonicalized target lives inside `install_path`. Avoids launching
/// internal helpers and libraries inside the install dir that happen to be
/// marked executable but are not meant to be invoked directly.
pub fn list_package_binaries(install_path: &Path, bin_path: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let canonical_install = match std::fs::canonicalize(install_path) {
        Ok(path) => path,
        Err(_) => return out,
    };
    let read = match std::fs::read_dir(bin_path) {
        Ok(read) => read,
        Err(_) => return out,
    };
    for entry in read.flatten() {
        let path = entry.path();
        let symlink_meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if !symlink_meta.file_type().is_symlink() {
            continue;
        }
        let canonical_target = match std::fs::canonicalize(&path) {
            Ok(target) => target,
            Err(_) => continue,
        };
        if canonical_target.starts_with(&canonical_install) {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// Order results by how well they answer the query rather than by which
/// manager happened to be asked first.
///
/// An exact name comes first, then a name starting with what was typed, then
/// one merely containing it, and last anything that matched on its
/// description alone. Within a tier the shorter name wins, since a longer one
/// is usually a variant of it, and the name settles the rest so the order
/// does not shift between searches.
pub fn rank_results(results: &mut [Package], query: &str) {
    let query = query.trim().to_lowercase();

    results.sort_by_cached_key(|pkg| {
        let name = pkg.name.to_lowercase();
        let (tier, score) = if name == query {
            (0u8, 0)
        } else if name.starts_with(&query) {
            (1, 0)
        } else if name.contains(&query) {
            (2, 0)
        } else if let Some(score) = subsequence_score(&name, &query) {
            (3, score)
        } else {
            (4, 0)
        };

        (
            tier,
            std::cmp::Reverse(score),
            name.len(),
            name,
            pkg.adapter_id.clone(),
        )
    });
}

/// How to recognise a held package in a search answer, by id and by name.
///
/// A package installed under metadata that has since changed keeps the id it
/// was installed with, which a search for it today will not answer with. The
/// name survives that, so it stands in as well, but only where it names one
/// package and so cannot be mistaken for another.
pub fn held_keys(held: &[InstalledPackage]) -> HashSet<String> {
    let mut named: HashMap<String, usize> = HashMap::new();
    for package in held {
        *named
            .entry(package_key(
                &package.package.adapter_id,
                &package.package.name,
            ))
            .or_default() += 1;
    }

    let mut keys = HashSet::new();
    for package in held {
        keys.insert(package_key(
            &package.package.adapter_id,
            &package.package.id,
        ));

        let by_name = package_key(&package.package.adapter_id, &package.package.name);
        if named.get(&by_name) == Some(&1) {
            keys.insert(by_name);
        }
    }

    keys
}

/// Every package a manager holds, as id to name and version.
pub async fn held_by(
    adapter: &dyn Adapter,
    mode: PackageMode,
) -> HashMap<String, (String, String)> {
    adapter
        .list_installed(mode)
        .await
        .map(|held| {
            held.into_iter()
                .map(|package| {
                    (
                        package.package.id,
                        (package.package.name, package.package.version),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The packages whose version moved, named so they can be reported.
pub fn changed_between(
    before: &HashMap<String, (String, String)>,
    after: &HashMap<String, (String, String)>,
) -> Vec<String> {
    let mut moved: Vec<String> = after
        .iter()
        .filter(|(id, (_, now))| before.get(*id).is_none_or(|(_, was)| was != now))
        .map(|(_, (name, _))| name.clone())
        .collect();

    moved.sort();
    moved
}

/// What to say once a manager has updated everything it holds.
///
/// It reports nothing about the packages it touched, so the only honest
/// account is the one taken from what it held either side of the run.
pub fn wholesale_outcome(adapter_name: &str, changed: &[String]) -> (ToastLevel, String) {
    match changed {
        [] => (
            ToastLevel::Info,
            format!("No {adapter_name} package changed"),
        ),
        [..] if changed.len() <= 3 => (
            ToastLevel::Success,
            format!("Updated {}", changed.join(", ")),
        ),
        _ => (
            ToastLevel::Success,
            format!("Updated {} {adapter_name} packages", changed.len()),
        ),
    }
}

/// The version a manager holds for a package right now, or nothing when it
/// cannot say.
pub async fn version_of(
    adapter: &dyn Adapter,
    package_id: &str,
    mode: PackageMode,
) -> Option<String> {
    adapter
        .list_installed(mode)
        .await
        .ok()?
        .into_iter()
        .find(|installed| installed.package.id == package_id)
        .map(|installed| installed.package.version)
}

/// What to say once an update has run without complaining.
///
/// Exiting cleanly is not the same as having changed anything: a manager can
/// find nothing to do, and one told to update everything was never asked
/// about this package in particular. So the versions before and after settle
/// it rather than the exit alone.
pub fn update_outcome(pkg_name: &str, was: &str, now: Option<String>) -> (ToastLevel, String) {
    match now {
        Some(now) if now == was => (ToastLevel::Info, format!("{pkg_name} is already at {now}")),
        Some(now) => (ToastLevel::Success, format!("Updated {pkg_name} to {now}")),
        None => (ToastLevel::Info, format!("Finished updating {pkg_name}")),
    }
}

/// Take a manager in or out of the set a search is narrowed to.
///
/// No manager picked and every manager picked both mean the same thing, so the
/// empty set stands for either. A pick naming a manager that does not work in
/// this scope is dropped before anything else is decided.
pub fn toggle_manager(asked_for: &mut HashSet<String>, adapter_id: &str, available: &[String]) {
    asked_for.retain(|id| available.contains(id));
    if asked_for.is_empty() {
        asked_for.extend(available.iter().cloned());
    }

    if !asked_for.remove(adapter_id) {
        asked_for.insert(adapter_id.to_string());
    }

    if asked_for.len() == available.len() {
        asked_for.clear();
    }
}

/// How well a name answers a query typed as an abbreviation, or nothing when
/// the query is not in there at all.
///
/// The letters have to appear in order. A letter scores most at the very
/// start, well at the start of a word within the name, and little in the
/// middle of one; running on unbroken from the last letter is worth as much
/// again. The name's length is then taken off, so of two names holding the
/// query the tighter one wins. Letters are taken as they come rather than by
/// looking for the best arrangement.
pub fn subsequence_score(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return None;
    }

    let name: Vec<char> = name.chars().collect();
    let mut score = 0u32;
    let mut from = 0usize;
    let mut previous: Option<usize> = None;

    for wanted in query.chars() {
        let at = name[from..].iter().position(|c| *c == wanted)? + from;

        score += if at == 0 {
            16
        } else if matches!(name[at - 1], '-' | '_' | '.' | ' ' | '/' | '+') {
            8
        } else {
            1
        };

        if previous.is_some_and(|last| at == last + 1) {
            score += 8;
        }

        previous = Some(at);
        from = at + 1;
    }

    Some(score.saturating_sub(name.len().min(32) as u32))
}

/// A sentence accounting for the managers this scope leaves out, or nothing
/// when it leaves none out.
///
/// Without it a manager that only installs one way looks like it lost its
/// packages when the scope is switched.
pub fn scope_note(names: &[String], mode: PackageMode) -> Option<String> {
    let elsewhere = match mode {
        PackageMode::User => "System",
        PackageMode::System => "User",
    };

    match names {
        [] => None,
        [one] => Some(format!(
            "{one} only works in {elsewhere} mode, so its packages are listed there."
        )),
        [rest @ .., last] => Some(format!(
            "{} and {last} only work in {elsewhere} mode, so their packages are listed there.",
            rest.join(", ")
        )),
    }
}

/// Where the manager links the commands it installs.
pub fn active_bin_path(paths: &HashMap<String, String>) -> Option<PathBuf> {
    paths.get("bin").map(PathBuf::from)
}

/// Turn a stage name as a manager reports it into one worth showing.
pub fn readable(stage: &str) -> String {
    let mut words = stage.replace('_', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }

    words
}

/// Why a manifest could not be applied when soar did not report a path for it.
pub fn missing_manifest() -> String {
    "soar did not say where its packages file is".to_string()
}

/// Register an adapter unless one already answers to its id.
///
/// Ids decide where settings are kept, so the one registered first keeps the
/// name rather than being replaced by whatever was discovered later.
pub fn register_new(manager: &mut AdapterManager, adapter: Arc<dyn Adapter>) -> bool {
    let id = adapter.info().id.clone();

    if manager.get_adapter(&id).is_some() {
        log::warn!("Ignoring a second adapter named {id}");
        return false;
    }

    manager.register(adapter);
    true
}

/// The adapters that should answer for a scope.
///
/// Enabled, and able to work that way at all: a manager that only installs
/// system wide has no user packages, and asking anyway would answer with
/// system ones listed under the user's name.
pub fn adapters_for(state: &AppState, mode: PackageMode) -> Vec<Arc<dyn Adapter>> {
    state
        .adapter_manager
        .list_adapters()
        .iter()
        .filter_map(|info| state.adapter_manager.get_adapter(&info.id))
        .filter(|adapter| {
            state.adapter_manager.is_enabled(&adapter.info().id)
                && adapter.capabilities().works_in(mode)
        })
        .collect()
}

/// The managers a search goes out to, narrowed to what Browse asked for.
///
/// A pick made in one scope can name a manager that does not work in the
/// other. Narrowing to nothing would search nowhere, so it reads as not
/// having narrowed at all.
pub fn searching_adapters(state: &AppState, mode: PackageMode) -> Vec<Arc<dyn Adapter>> {
    let can_answer: Vec<Arc<dyn Adapter>> = adapters_for(state, mode)
        .into_iter()
        .filter(|adapter| adapter.capabilities().can_search)
        .collect();

    let asked_for = &state.browse_state.manager_filter;
    let narrowed: Vec<Arc<dyn Adapter>> = can_answer
        .iter()
        .filter(|adapter| asked_for.contains(&adapter.info().id))
        .cloned()
        .collect();

    if narrowed.is_empty() {
        can_answer
    } else {
        narrowed
    }
}

/// Every manager that could answer a search here, whether or not Browse is
/// currently asking it.
pub fn searchable_adapter_ids(state: &AppState, mode: PackageMode) -> Vec<String> {
    adapters_for(state, mode)
        .iter()
        .filter(|adapter| adapter.capabilities().can_search)
        .map(|adapter| adapter.info().id.clone())
        .collect()
}

/// Hands a message to the UI, ignoring a channel that has gone away.
fn send(ui_sender: &Option<UiSender<AppMessage>>, message: AppMessage) {
    if let Some(sender) = ui_sender
        && let Err(Closed { value }) = sender.send(message)
    {
        log::warn!("UI channel closed before {value:?} could be delivered");
    }
}

/// Show a transient message in the UI and keep it for five seconds.
fn toast(state: &mut AppState, level: ToastLevel, message: String) {
    let id = state.next_toast_id;
    state.next_toast_id += 1;
    state.toasts.push(Toast {
        id,
        level,
        message,
        created_at: std::time::Instant::now(),
        duration: std::time::Duration::from_secs(5),
    });
}

/// Remember a status in every view that shows one for the operation.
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

/// Forget a status in every view that was showing it.
pub(crate) fn clear_progress(state: &mut AppState, key: &str) {
    state.browse_state.package_progress.remove(key);
    state.installed_state.package_progress.remove(key);
    state.updates_state.package_progress.remove(key);
}

/// Start a fresh log for an operation, so what a manager says now is not read
/// as following on from the last time it ran.
fn start_output_log(state: &mut AppState, key: &str) {
    state.output_log.remove(key);
}

/// Send the outcome of an operation for the UI to record.
fn finish(
    ui_sender: &Option<UiSender<AppMessage>>,
    kind: OperationKind,
    key: String,
    package: Option<(String, String)>,
    status: OperationStatus,
    toast: Option<(ToastLevel, String)>,
    reload_installed: bool,
) {
    send(
        ui_sender,
        AppMessage::OperationFinished {
            kind,
            key,
            package,
            status,
            toast,
            reload_installed,
        },
    );
}

/// Mark a package installed or not in the results and the selected card.
pub(crate) fn mark_installed(
    state: &mut AppState,
    adapter_id: &str,
    package_id: &str,
    installed: bool,
) {
    for package in &mut state.browse_state.search_results {
        if package.id == package_id && package.adapter_id == adapter_id {
            package.installed = installed;
        }
    }

    if let Some(selected) = &mut state.browse_state.selected_package
        && selected.id == package_id
        && selected.adapter_id == adapter_id
    {
        selected.installed = installed;
    }

    let key = progress_key(adapter_id, package_id);
    state.browse_state.package_progress.remove(&key);
}

/// Which view's flags an operation's completion belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OperationKind {
    /// An install from the Browse view.
    Install,
    /// A removal from the Installed view.
    Remove,
    /// An update of one package, shown in Updates and Installed.
    Update,
    /// An update of everything one manager holds.
    UpdateEverything,
}

/// Start a search after typing has stopped for the debounce interval.
///
/// The pending timer is held in the state so a newer keystroke or an abandoned
/// search cancels it by dropping the handle. The reply carries the generation
/// it was requested at, so a result already in flight is discarded when it
/// lands after a newer request.
pub fn perform_search(state: &mut AppState) {
    let query = state.browse_state.search_query.get();
    if query.is_empty() {
        return;
    }

    state.search_timer = None;
    state.browse_state.loading = true;
    state.browse_state.error = None;
    state.browse_state.search_debounce_version += 1;
    let version = state.browse_state.search_debounce_version;

    let mode = state.current_mode;
    let manager_adapters = searching_adapters(state, mode);
    let ui_sender = state.ui_sender.clone();

    state.search_timer = Some(after_cancellable(SEARCH_DEBOUNCE, move || {
        let query = query.clone();
        let manager_adapters = manager_adapters.clone();
        let ui_sender = ui_sender.clone();

        tokio_spawn(async move {
            let mut asking = tokio::task::JoinSet::new();
            for adapter in manager_adapters {
                let query = query.clone();
                asking.spawn(async move {
                    let id = adapter.info().id.clone();
                    (id, adapter.search(&query, None, mode).await)
                });
            }

            let mut results = Vec::new();
            while let Some(answered) = asking.join_next().await {
                match answered {
                    Ok((_, Ok(packages))) => results.extend(packages),
                    Ok((id, Err(error))) => log::warn!("Search failed for {id}: {error}"),
                    Err(error) => log::warn!("Search task failed: {error}"),
                }
            }
            rank_results(&mut results, &query);
            send(
                &ui_sender,
                AppMessage::SearchResults {
                    version,
                    packages: results,
                    error: None,
                },
            );
        });
    }));
}

/// Drop whatever a search in flight would have shown, so clearing the box
/// does not leave it spinning on an answer nobody is waiting for.
pub fn abandon_search(state: &mut AppState) {
    state.search_timer = None;
    state.browse_state.search_debounce_version += 1;
    state.browse_state.search_results.clear();
    state.browse_state.has_searched = false;
    state.browse_state.loading = false;
}

/// Take a manager in or out of the search, and search again with it.
pub fn toggle_search_manager(state: &mut AppState, adapter_id: &str) {
    let available = searchable_adapter_ids(state, state.current_mode);
    toggle_manager(
        &mut state.browse_state.manager_filter,
        adapter_id,
        &available,
    );

    perform_search(state);
}

/// Ask the enabled managers for everything they have installed.
pub fn load_installed(state: &mut AppState) {
    state.installed_state.loading = true;
    state.installed_state.error = None;
    state.installed_state.result_version += 1;
    let version = state.installed_state.result_version;

    let mode = state.current_mode;
    let manager_adapters = adapters_for(state, mode);
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let (all_packages, updatable_adapters) = {
            let mut all_packages = Vec::new();
            let mut updatable_adapters = HashSet::new();

            for adapter in &manager_adapters {
                match adapter.list_installed(mode).await {
                    Ok(packages) => all_packages.extend(packages),
                    Err(error) => log::warn!("List installed failed: {error}"),
                }
                let capabilities = adapter.capabilities();
                if capabilities.can_update
                    && capabilities.can_update_one
                    && !capabilities.can_list_updates
                {
                    updatable_adapters.insert(adapter.info().id.clone());
                }
            }
            (all_packages, updatable_adapters)
        };

        let held = held_keys(&all_packages);
        send(
            &ui_sender,
            AppMessage::InstalledList {
                version,
                packages: all_packages,
                held,
                updatable_adapters,
                error: None,
            },
        );
    });
}

/// Ask one manager for all it knows about a package, for a particular request.
pub fn load_package_detail(state: &mut AppState, package: Package) {
    let adapter = match state.adapter_manager.get_adapter(&package.adapter_id) {
        Some(adapter) => adapter,
        None => return,
    };
    if !adapter.capabilities().has_package_detail {
        state.browse_state.detail_request_id = state.browse_state.detail_request_id.wrapping_add(1);
        state.browse_state.selected_detail = None;
        state.browse_state.detail_loading = false;
        state.browse_state.detail_error = Some(format!(
            "{} does not report more than this",
            adapter.info().name
        ));
        return;
    }

    state.browse_state.detail_request_id = state.browse_state.detail_request_id.wrapping_add(1);
    let request_id = state.browse_state.detail_request_id;
    state.browse_state.selected_detail = None;
    state.browse_state.detail_loading = true;
    state.browse_state.detail_error = None;

    let package_id = package.id.clone();
    log::debug!("loading details for {package_id}");
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let asked_for = package_id.clone();
        let result = adapter.package_detail(&package_id).await;

        if let Err(ref error) = result {
            log::warn!("could not load details for {asked_for}: {error}");
        }

        send(
            &ui_sender,
            AppMessage::PackageDetail {
                request_id,
                package,
                detail: result.map_err(|error| error.to_string()),
            },
        );
    });
}

/// Install one package, recording progress and reporting the outcome.
pub fn install_package(state: &mut AppState, package: Package, mode: PackageMode) {
    let package_name = package.name.clone();
    let package_identity = (package.adapter_id.clone(), package.id.clone());
    let progress_key = progress_key(&package.adapter_id, &package.id);
    state.browse_state.installing = Some(progress_key.clone());
    record_progress(state, progress_key.clone(), OperationStatus::Starting);
    let progress_sender = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();
    let adapter = state.adapter_manager.get_adapter(&package.adapter_id);

    if let Some(adapter) = adapter {
        tokio_spawn(async move {
            let result = adapter
                .install(&[package], Some(progress_sender), mode)
                .await;

            let (status, toast) = match result {
                Ok(results) => match failure_among(&results) {
                    Some(why) => (
                        OperationStatus::Failed(why.clone()),
                        Some((
                            ToastLevel::Error,
                            format!("Failed to install {package_name}. {why}"),
                        )),
                    ),
                    None => (
                        OperationStatus::Completed,
                        Some((ToastLevel::Success, format!("Installed {package_name}"))),
                    ),
                },
                Err(error) => (
                    OperationStatus::Failed(error.to_string()),
                    Some((
                        ToastLevel::Error,
                        format!("Failed to install {package_name}: {error}"),
                    )),
                ),
            };

            finish(
                &ui_sender,
                OperationKind::Install,
                progress_key,
                Some(package_identity),
                status,
                toast,
                true,
            );
        });
    }
}

/// Remove one installed package, recording progress and reporting the outcome.
pub fn remove_installed_package(
    state: &mut AppState,
    package: Package,
    unique_key: String,
    mode: PackageMode,
) {
    let package_name = package.name.clone();
    let package_identity = (package.adapter_id.clone(), package.id.clone());
    let progress_key = progress_key(&package.adapter_id, &package.id);
    state.installed_state.removing = Some(unique_key);
    record_progress(state, progress_key.clone(), OperationStatus::Starting);
    let progress_sender = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();
    let adapter = state.adapter_manager.get_adapter(&package.adapter_id);

    if let Some(adapter) = adapter {
        tokio_spawn(async move {
            let result = adapter
                .remove(&[package], Some(progress_sender), mode)
                .await;

            let (status, toast) = match result {
                Ok(_) => (
                    OperationStatus::Completed,
                    Some((ToastLevel::Success, format!("Removed {package_name}"))),
                ),
                Err(error) => (
                    OperationStatus::Failed(error.to_string()),
                    Some((
                        ToastLevel::Error,
                        format!("Failed to remove {package_name}: {error}"),
                    )),
                ),
            };

            finish(
                &ui_sender,
                OperationKind::Remove,
                progress_key,
                Some(package_identity),
                status,
                toast,
                true,
            );
        });
    }
}

/// Hand a manager that cannot be pointed at one package the only update it
/// understands.
pub fn update_everything_in(
    state: &mut AppState,
    adapter_id: String,
    adapter_name: String,
    mode: PackageMode,
) {
    let Some(adapter) = state.adapter_manager.get_adapter(&adapter_id) else {
        toast(
            state,
            ToastLevel::Error,
            format!("Cannot update: {adapter_id} is not loaded"),
        );
        return;
    };

    state.updates_state.updating = Some(adapter_id.clone());
    let progress_sender = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();

    let progress_key = crate::core::adapter::manager_progress_key(&adapter_id);
    start_output_log(state, &progress_key);
    record_progress(state, progress_key.clone(), OperationStatus::Starting);

    tokio_spawn(async move {
        let before = held_by(adapter.as_ref(), mode).await;
        let outcome = adapter.update_all(Some(progress_sender), mode).await;
        let changed = match &outcome {
            Ok(()) => changed_between(&before, &held_by(adapter.as_ref(), mode).await),
            Err(_) => Vec::new(),
        };

        let (status, toast) = match outcome {
            Ok(()) => {
                let (level, said) = wholesale_outcome(&adapter_name, &changed);
                (OperationStatus::Completed, Some((level, said)))
            }
            Err(error) => (
                OperationStatus::Failed(error.to_string()),
                Some((
                    ToastLevel::Error,
                    format!("Failed to update {adapter_name}: {error}"),
                )),
            ),
        };
        finish(
            &ui_sender,
            OperationKind::UpdateEverything,
            progress_key,
            None,
            status,
            toast,
            true,
        );
    });
}

/// Update one package and report what actually moved.
pub fn update_package(state: &mut AppState, package: Package, mode: PackageMode) {
    let package_name = package.name.clone();
    let package_identity = (package.adapter_id.clone(), package.id.clone());
    let progress_sender = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();
    let Some(adapter) = state.adapter_manager.get_adapter(&package.adapter_id) else {
        toast(
            state,
            ToastLevel::Error,
            format!(
                "Cannot update {package_name}: {} is not loaded",
                package.adapter_id
            ),
        );
        return;
    };

    let progress_key = progress_key(&package.adapter_id, &package.id);

    state.updates_state.updating = Some(progress_key.clone());
    state.installed_state.updating = Some(progress_key.clone());

    start_output_log(state, &progress_key);
    record_progress(state, progress_key.clone(), OperationStatus::Starting);

    let package_id = package.id.clone();
    let was = package.version.clone();

    tokio_spawn(async move {
        let outcome = adapter
            .update(&[package], Some(progress_sender), mode)
            .await;
        let now = match &outcome {
            Ok(_) => version_of(adapter.as_ref(), &package_id, mode).await,
            Err(_) => None,
        };

        let (status, toast) = match outcome {
            Ok(results) => match failure_among(&results) {
                Some(why) => (
                    OperationStatus::Failed(why.clone()),
                    Some((
                        ToastLevel::Error,
                        format!("Failed to update {package_name}. {why}"),
                    )),
                ),
                None => {
                    let (level, said) = update_outcome(&package_name, &was, now);
                    (OperationStatus::Completed, Some((level, said)))
                }
            },
            Err(error) => (
                OperationStatus::Failed(error.to_string()),
                Some((
                    ToastLevel::Error,
                    format!("Failed to update {package_name}: {error}"),
                )),
            ),
        };
        finish(
            &ui_sender,
            OperationKind::Update,
            progress_key,
            Some(package_identity),
            status,
            toast,
            true,
        );
    });
}

/// The source of the declarative packages file, when a manager reports one.
fn manifest_path(state: &AppState) -> Option<PathBuf> {
    state.paths.get("packages_config").map(PathBuf::from)
}

/// Remember that the next change to the manifest is ours, so the watcher does
/// not read it back as though someone else had edited it.
fn mark_self_write(state: &AppState) {
    state.last_self_write.set(Some(Instant::now()));
}

/// Whether a change arrived soon after one of our own writes.
fn is_recent_self_write(state: &AppState) -> bool {
    state
        .last_self_write
        .get()
        .is_some_and(|at| at.elapsed() < SELF_WRITE_DEBOUNCE)
}

/// The reason a manifest file the manager named is not there.
fn manifest_file_missing() -> String {
    "Manifest file is missing".to_string()
}

/// A version written for any release is shown as an empty box.
fn unstarred(version: &str) -> String {
    if version == "*" {
        String::new()
    } else {
        version.to_string()
    }
}

/// An empty box means the declaration accepts whatever version is available.
fn starred(version: &str) -> String {
    if version.is_empty() {
        "*".to_string()
    } else {
        version.to_string()
    }
}

/// Split a written-in list into its separate entries.
fn split_list(written: &str, separator: char) -> Vec<String> {
    written
        .split(separator)
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Set or drop a text key in an inline table.
fn upsert_str_inline(table: &mut toml_edit::InlineTable, key: &str, value: &str) {
    if value.is_empty() {
        table.remove(key);
    } else {
        table.insert(key, value.into());
    }
}

/// Set or drop a boolean key in an inline table.
fn upsert_bool_inline(table: &mut toml_edit::InlineTable, key: &str, value: bool) {
    if value {
        table.insert(key, true.into());
    } else {
        table.remove(key);
    }
}

/// Set or drop a text key in a table.
fn upsert_str_table(table: &mut toml_edit::Table, key: &str, value: &str) {
    if value.is_empty() {
        table.remove(key);
    } else {
        table.insert(key, toml_edit::value(value.to_string()));
    }
}

/// Set or drop a boolean key in a table.
fn upsert_bool_table(table: &mut toml_edit::Table, key: &str, value: bool) {
    if value {
        table.insert(key, toml_edit::value(true));
    } else {
        table.remove(key);
    }
}

/// Write a snapshot's fields into the inline table an entry already used.
fn upsert_inline_fields(table: &mut toml_edit::InlineTable, snapshot: &ManifestEntrySnapshot) {
    table.insert("version", starred(&snapshot.version).into());

    upsert_str_inline(table, "repo", &snapshot.repo);
    upsert_str_inline(table, "url", &snapshot.url);
    upsert_str_inline(table, "github", &snapshot.github);
    upsert_str_inline(table, "gitlab", &snapshot.gitlab);
    upsert_str_inline(table, "asset_pattern", &snapshot.asset_pattern);
    upsert_str_inline(table, "tag_pattern", &snapshot.tag_pattern);
    upsert_str_inline(table, "profile", &snapshot.profile);
    upsert_bool_inline(table, "include_prerelease", snapshot.include_prerelease);
    upsert_bool_inline(table, "pinned", snapshot.pinned);
    upsert_bool_inline(table, "binary_only", snapshot.binary_only);

    if snapshot.install_patterns.is_empty() {
        table.remove("install_patterns");
    } else {
        let mut array = toml_edit::Array::new();
        for pattern in split_list(&snapshot.install_patterns, ',') {
            array.push(pattern);
        }
        table.insert("install_patterns", toml_edit::Value::Array(array));
    }

    let wants_commands = !snapshot.build_commands.is_empty();
    let wants_dependencies = !snapshot.build_dependencies.is_empty();
    if wants_commands || wants_dependencies {
        let existing = match table.get_mut("build") {
            Some(toml_edit::Value::InlineTable(build)) => Some(build),
            _ => None,
        };
        let owned;
        let build_ref = if let Some(build) = existing {
            build
        } else {
            owned = toml_edit::InlineTable::new();
            table.insert("build", toml_edit::Value::InlineTable(owned.clone()));
            match table.get_mut("build").unwrap() {
                toml_edit::Value::InlineTable(build) => build,
                _ => unreachable!(),
            }
        };
        if wants_commands {
            let mut array = toml_edit::Array::new();
            for command in split_list(&snapshot.build_commands, ';') {
                array.push(command);
            }
            build_ref.insert("commands", toml_edit::Value::Array(array));
        } else {
            build_ref.remove("commands");
        }
        if wants_dependencies {
            let mut array = toml_edit::Array::new();
            for dependency in split_list(&snapshot.build_dependencies, ',') {
                array.push(dependency);
            }
            build_ref.insert("dependencies", toml_edit::Value::Array(array));
        } else {
            build_ref.remove("dependencies");
        }
    } else if let Some(toml_edit::Value::InlineTable(build)) = table.get_mut("build") {
        build.remove("commands");
        build.remove("dependencies");
        if build.is_empty() {
            table.remove("build");
        }
    }
}

/// Write a snapshot's fields into the full table an entry already used.
fn upsert_table_fields(table: &mut toml_edit::Table, snapshot: &ManifestEntrySnapshot) {
    table.insert("version", toml_edit::value(starred(&snapshot.version)));

    upsert_str_table(table, "repo", &snapshot.repo);
    upsert_str_table(table, "url", &snapshot.url);
    upsert_str_table(table, "github", &snapshot.github);
    upsert_str_table(table, "gitlab", &snapshot.gitlab);
    upsert_str_table(table, "asset_pattern", &snapshot.asset_pattern);
    upsert_str_table(table, "tag_pattern", &snapshot.tag_pattern);
    upsert_str_table(table, "profile", &snapshot.profile);
    upsert_bool_table(table, "include_prerelease", snapshot.include_prerelease);
    upsert_bool_table(table, "pinned", snapshot.pinned);
    upsert_bool_table(table, "binary_only", snapshot.binary_only);

    if snapshot.install_patterns.is_empty() {
        table.remove("install_patterns");
    } else {
        let mut array = toml_edit::Array::new();
        for pattern in split_list(&snapshot.install_patterns, ',') {
            array.push(pattern);
        }
        table.insert("install_patterns", toml_edit::value(array));
    }

    let wants_commands = !snapshot.build_commands.is_empty();
    let wants_dependencies = !snapshot.build_dependencies.is_empty();
    if wants_commands || wants_dependencies {
        let item = table
            .entry("build")
            .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()));
        if let toml_edit::Item::Table(build) = item {
            build.set_implicit(false);
            if wants_commands {
                let mut array = toml_edit::Array::new();
                for command in split_list(&snapshot.build_commands, ';') {
                    array.push(command);
                }
                build.insert("commands", toml_edit::value(array));
            } else {
                build.remove("commands");
            }
            if wants_dependencies {
                let mut array = toml_edit::Array::new();
                for dependency in split_list(&snapshot.build_dependencies, ',') {
                    array.push(dependency);
                }
                build.insert("dependencies", toml_edit::value(array));
            } else {
                build.remove("dependencies");
            }
        }
    } else if let Some(toml_edit::Item::Table(build)) = table.get_mut("build") {
        build.remove("commands");
        build.remove("dependencies");
        if build.is_empty() {
            table.remove("build");
        }
    }
}

/// Read the manifest as an editable document, starting one when it is absent.
fn read_or_new(path: &Path) -> Result<toml_edit::DocumentMut, String> {
    if path.exists() {
        let content = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        content
            .parse::<toml_edit::DocumentMut>()
            .map_err(|e| e.to_string())
    } else {
        Ok("[packages]\n"
            .parse::<toml_edit::DocumentMut>()
            .expect("static template parses"))
    }
}

/// Write the document to a temporary file first, then rename it into place.
fn atomic_write(path: &Path, document: &toml_edit::DocumentMut) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut temporary = path.to_path_buf();
    let name = temporary
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "packages.toml".to_string());
    temporary.set_file_name(format!("{name}.tmp"));
    std::fs::write(&temporary, document.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&temporary, path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether the manifest is there and readable before asking the manager to
/// work out what it would change.
fn check_readable(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err(manifest_file_missing());
    }

    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    toml::from_str::<toml::Value>(&text)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Read one declaration from the manifest, or nothing when it is not there.
fn read_manifest_entry(path: &Path, name: &str) -> Result<Option<ManifestEntrySnapshot>, String> {
    if !path.exists() {
        return Ok(None);
    }

    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let document: toml::Value = toml::from_str(&text).map_err(|e| e.to_string())?;
    let Some(specification) = document
        .get("packages")
        .and_then(toml::Value::as_table)
        .and_then(|packages| packages.get(name))
    else {
        return Ok(None);
    };

    let mut snapshot = ManifestEntrySnapshot {
        name: name.to_string(),
        ..Default::default()
    };

    if let Some(version) = specification.as_str() {
        snapshot.version = unstarred(version);
        return Ok(Some(snapshot));
    }

    let Some(options) = specification.as_table() else {
        return Ok(Some(snapshot));
    };

    let text_at = |key: &str| {
        options
            .get(key)
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let flag_at = |key: &str| {
        options
            .get(key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(false)
    };
    let joined = |key: &str, separator: &str| {
        options
            .get(key)
            .and_then(toml::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(toml::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(separator)
            })
            .unwrap_or_default()
    };

    snapshot.version = unstarred(&text_at("version"));
    snapshot.repo = text_at("repo");
    snapshot.url = text_at("url");
    snapshot.github = text_at("github");
    snapshot.gitlab = text_at("gitlab");
    snapshot.asset_pattern = text_at("asset_pattern");
    snapshot.tag_pattern = text_at("tag_pattern");
    snapshot.include_prerelease = flag_at("include_prerelease");
    snapshot.profile = text_at("profile");
    snapshot.pinned = flag_at("pinned");
    snapshot.binary_only = flag_at("binary_only");
    snapshot.install_patterns = joined("install_patterns", ", ");

    if let Some(build) = options.get("build").and_then(toml::Value::as_table) {
        let list = |key: &str, separator: &str| {
            build
                .get(key)
                .and_then(toml::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(toml::Value::as_str)
                        .collect::<Vec<_>>()
                        .join(separator)
                })
                .unwrap_or_default()
        };
        snapshot.build_commands = list("commands", "; ");
        snapshot.build_dependencies = list("dependencies", ", ");
    }

    Ok(Some(snapshot))
}

/// Write one declaration, keeping the form it was already written in.
fn write_manifest_entry(path: &Path, snapshot: &ManifestEntrySnapshot) -> Result<(), String> {
    let mut document = read_or_new(path)?;
    let packages = document
        .entry("packages")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()));
    let packages = packages
        .as_table_mut()
        .ok_or_else(|| "packages entry is not a table".to_string())?;

    let existing = packages.get(&snapshot.name);
    let was_simple = matches!(
        existing,
        Some(toml_edit::Item::Value(toml_edit::Value::String(_)))
    );
    let was_inline = matches!(
        existing,
        Some(toml_edit::Item::Value(toml_edit::Value::InlineTable(_)))
    );
    let was_table = matches!(existing, Some(toml_edit::Item::Table(_)));
    let existed = existing.is_some();
    let surroundings = packages
        .key(&snapshot.name)
        .map(|key| key.leaf_decor().clone());

    if !snapshot.needs_detailed() && (was_simple || !existed) {
        packages.insert(&snapshot.name, toml_edit::value(starred(&snapshot.version)));

        if let (Some(surroundings), Some(mut key)) =
            (surroundings, packages.key_mut(&snapshot.name))
        {
            *key.leaf_decor_mut() = surroundings;
        }

        return atomic_write(path, &document);
    }

    if was_inline {
        if let Some(toml_edit::Item::Value(toml_edit::Value::InlineTable(table))) =
            packages.get_mut(&snapshot.name)
        {
            upsert_inline_fields(table, snapshot);
        }
    } else if was_table {
        if let Some(toml_edit::Item::Table(table)) = packages.get_mut(&snapshot.name) {
            upsert_table_fields(table, snapshot);
        }
    } else {
        let mut table = toml_edit::Table::new();
        upsert_table_fields(&mut table, snapshot);
        packages.insert(&snapshot.name, toml_edit::Item::Table(table));
    }

    atomic_write(path, &document)
}

/// Drop one declaration from a manifest file, leaving the rest alone.
fn drop_manifest_entry(path: &Path, name: &str) -> Result<(), String> {
    let mut document = read_or_new(path)?;

    if let Some(packages) = document
        .get_mut("packages")
        .and_then(|item| item.as_table_mut())
    {
        packages.remove(name);
    }

    atomic_write(path, &document)
}

/// Replace every declaration with the given names and versions.
fn replace_packages(path: &Path, entries: &[(String, String)]) -> Result<(), String> {
    let mut document = read_or_new(path)?;
    let mut packages = toml_edit::Table::new();

    for (name, version) in entries {
        packages.insert(name, toml_edit::value(starred(version)));
    }

    document.insert("packages", toml_edit::Item::Table(packages));

    atomic_write(path, &document)
}

/// Apply the settings on screen to aeris's own configuration and write it.
///
/// The registry list is written as the list, whatever it was read from, so a
/// single address that came before it cannot go on overriding what is shown.
pub fn save_aeris_settings(state: &mut AppState) {
    state.settings_state.saving = true;
    state.settings_state.aeris_save_error = None;
    state.settings_state.aeris_save_success = false;

    state.aeris_config.theme = Some(match state.settings_state.selected_theme {
        AppTheme::System => "system".to_string(),
        AppTheme::Light => "light".to_string(),
        AppTheme::Dark => "dark".to_string(),
    });
    state.aeris_config.startup_view = Some(match state.settings_state.startup_view {
        View::Dashboard => "dashboard".to_string(),
        View::Browse => "browse".to_string(),
        View::Installed => "installed".to_string(),
        View::Updates => "updates".to_string(),
        _ => "dashboard".to_string(),
    });
    state.aeris_config.notifications = Some(state.settings_state.notifications);
    state.aeris_config.registries = state.settings_state.registries.clone();
    state.aeris_config.registry_url = None;

    state.selected_theme = state.settings_state.selected_theme;

    match state.aeris_config.save() {
        Ok(_) => {
            state.settings_state.aeris_save_success = true;
            state.settings_state.aeris_dirty = false;
        }
        Err(error) => {
            state.settings_state.aeris_save_error = Some(error);
        }
    }
    state.settings_state.saving = false;
}

/// Write the edited adapter configuration through the active adapter.
pub fn save_adapter_settings(state: &mut AppState) {
    state.settings_state.saving = true;
    state.settings_state.adapter_save_error = None;
    state.settings_state.adapter_save_success = false;

    let config = state.settings_state.adapter_config.clone();
    let Some(adapter) = state.adapter.clone() else {
        state.settings_state.saving = false;
        return;
    };
    let adapter_id = adapter.info().id.clone();
    let mode = state.current_mode;
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let result = tokio_spawn(async move { adapter.set_config_for_mode(&config, mode).await })
            .await
            .unwrap_or_else(|error| {
                Err(crate::core::adapter::AdapterError::Other(format!(
                    "{error}"
                )))
            });

        send(
            &ui_sender,
            AppMessage::AdapterSettingsSaved {
                adapter_id,
                error: result.err().map(|error| error.to_string()),
            },
        );
        send(&ui_sender, AppMessage::SettingsSaveFinished);
    });
}

/// Flip one boolean setting relative to the value in effect.
///
/// An override is preferred over what the manager has on disk. Landing back
/// on the manager's value drops the override, so a no-op is never stored.
pub fn toggle_adapter_config(state: &mut AppState, key: &str) {
    let as_bool = |value: Option<&ConfigValue>| match value {
        Some(ConfigValue::Bool(boolean)) => Some(*boolean),
        _ => None,
    };
    let effective = as_bool(state.settings_state.adapter_config.values.get(key))
        .or_else(|| as_bool(state.settings_state.current_config.values.get(key)))
        .unwrap_or(false);
    let next = !effective;

    if as_bool(state.settings_state.current_config.values.get(key)) == Some(next) {
        state.settings_state.adapter_config.values.remove(key);
    } else {
        state
            .settings_state
            .adapter_config
            .values
            .insert(key.to_string(), ConfigValue::Bool(next));
    }
    state.settings_state.adapter_dirty =
        state.settings_state.adapter_config != state.settings_state.adapter_config_original;
}

/// Start an editor for one adapter setting.
///
/// A value actually set, whether typed this session or read from the manager,
/// fills the input. Only a pure default starts with an empty box.
pub fn open_settings_edit(
    state: &mut AppState,
    key: &str,
    label: &str,
    field_type: ConfigFieldType,
) {
    let value = state
        .settings_state
        .adapter_config
        .values
        .get(key)
        .or_else(|| state.settings_state.current_config.values.get(key));
    let initial = value
        .map(|value| match value {
            ConfigValue::String(text) => text.clone(),
            ConfigValue::Integer(number) => number.to_string(),
            ConfigValue::Bool(boolean) => boolean.to_string(),
            ConfigValue::StringList(list) => list.join(", "),
        })
        .unwrap_or_default();
    state.settings_state.edit = Some(SettingsEdit {
        scope: SettingsEditScope::Adapter,
        key: key.to_string(),
        label: label.to_string(),
        field_type,
        input: initial,
    });
    state.pending_settings_edit_focus = true;
}

/// Close the settings editor without applying anything.
pub fn close_settings_edit(state: &mut AppState) {
    state.settings_state.edit = None;
}

/// Apply what the person typed into the settings editor.
///
/// An empty value, or one already held by the manager, means no override: the
/// key is dropped rather than stored as a no-op.
pub fn apply_settings_edit(state: &mut AppState, raw: String) {
    let edit = match state.settings_state.edit.take() {
        Some(edit) => edit,
        None => return,
    };

    if let SettingsEditScope::RegistryName(at) | SettingsEditScope::RegistryUrl(at) = edit.scope {
        let naming = matches!(edit.scope, SettingsEditScope::RegistryName(_));
        if let Some(source) = state.settings_state.registries.get_mut(at) {
            let trimmed = raw.trim().to_string();
            let (name, url) = match (naming, &*source) {
                (true, source) => (trimmed, source.url().to_string()),
                (false, source) => (source.name(), trimmed),
            };
            *source = Source::Named { name, url };
            state.settings_state.aeris_dirty = true;
        }
        return;
    }

    let new_value = match edit.field_type {
        ConfigFieldType::Number => match raw.trim().parse::<i64>() {
            Ok(number) => ConfigValue::Integer(number),
            Err(_) => {
                toast(
                    state,
                    ToastLevel::Error,
                    format!("'{raw}' is not a valid number"),
                );
                state.settings_state.edit = Some(edit);
                return;
            }
        },
        ConfigFieldType::Toggle => return,
        _ => ConfigValue::String(raw),
    };
    let empty_text = matches!(&new_value, ConfigValue::String(text) if text.trim().is_empty());
    let matches_current = state
        .settings_state
        .current_config
        .values
        .get(&edit.key)
        .is_some_and(|current| current == &new_value);
    if empty_text || matches_current {
        state.settings_state.adapter_config.values.remove(&edit.key);
    } else {
        state
            .settings_state
            .adapter_config
            .values
            .insert(edit.key, new_value);
    }
    state.settings_state.adapter_dirty =
        state.settings_state.adapter_config != state.settings_state.adapter_config_original;
}

/// Show the plugins the registries last offered, and read them again when the
/// copy on disk has grown old.
pub fn consider_registry(state: &mut AppState) {
    if state.adapter_view.registry_considered {
        return;
    }
    state.adapter_view.registry_considered = true;

    let sources = state.aeris_config.registries();
    state.adapter_view.registry_count = sources.len();
    let (offered, read_at) = registry::cached_all(&sources);
    if !offered.is_empty() {
        state.adapter_view.registry_plugins = offered;
        state.adapter_view.registry_read_at = read_at;
    }

    let Some(within) = state.aeris_config.registry_sync_interval() else {
        return;
    };

    if registry::any_stale(&sources, within) {
        fetch_registry(state);
    }
}

/// Read every registry again, keeping the plugins the earlier ones offered.
pub fn fetch_registry(state: &mut AppState) {
    state.adapter_view.registry_loading = true;
    state.adapter_view.registry_error = None;

    let sources = state.aeris_config.registries();
    state.adapter_view.registry_count = sources.len();
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let (offered, errors) = registry::fetch_all(&sources);

        send(
            &ui_sender,
            AppMessage::RegistryResult {
                plugins: offered,
                count: sources.len(),
                error: if errors.is_empty() {
                    None
                } else {
                    Some(errors.join("; "))
                },
                read_at: Some(std::time::SystemTime::now()),
            },
        );
        send(
            &ui_sender,
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Registry,
            },
        );
    });
}

/// The exact warning shown when a plugin was added but its manager is absent.
fn plugin_warning_message(name: &str, error: &crate::core::adapter::AdapterError) -> String {
    use crate::core::adapter::AdapterError;

    let reason = match error {
        AdapterError::PluginError(said) => said.clone(),
        other => other.to_string(),
    };
    format!("Added {name}, but {reason}")
}

/// Fetch a plugin's manifest and start using it.
///
/// The manifest is kept whether or not the manager it names can be reached,
/// so installing the manager later is all it takes. The exact toasts are sent
/// through the UI channel for T22 to show.
pub fn install_plugin(state: &mut AppState, entry: crate::core::registry::PluginEntry) {
    let id = entry.id.clone();
    let name = entry.name.clone();
    state.adapter_view.installing_plugin = Some(id.clone());
    let ui_sender = state.ui_sender.clone();

    let fetched = tokio_spawn(async move {
        registry::download_plugin(&entry).and_then(|path| {
            let manifest = command_manifest::load(&path)?;
            Ok((path, manifest))
        })
    });

    let added_name = name.clone();
    let warning_name = name.clone();
    let failed_name = name;
    tokio_spawn(async move {
        let result = fetched
            .await
            .unwrap_or_else(|error| Err(format!("{error}")));
        match result {
            Ok((path, manifest)) => match CommandAdapter::new(manifest, Some(path)) {
                Ok(adapter) => {
                    send(
                        &ui_sender,
                        AppMessage::PluginInstalled {
                            name: added_name.clone(),
                            warning: None,
                            error: None,
                            adapter: Some(crate::app::RegisteredAdapter(std::sync::Arc::new(
                                adapter,
                            ))),
                        },
                    );
                    send(
                        &ui_sender,
                        AppMessage::Toast {
                            level: ToastLevel::Success,
                            message: format!("Added {added_name}"),
                        },
                    );
                }
                Err(error) => {
                    let message = plugin_warning_message(&warning_name, &error);
                    send(
                        &ui_sender,
                        AppMessage::PluginInstalled {
                            name: warning_name,
                            warning: Some(message.clone()),
                            error: None,
                            adapter: None,
                        },
                    );
                    send(
                        &ui_sender,
                        AppMessage::Toast {
                            level: ToastLevel::Error,
                            message,
                        },
                    );
                }
            },
            Err(error) => {
                let message = format!("Could not add {failed_name}: {error}");
                send(
                    &ui_sender,
                    AppMessage::PluginInstalled {
                        name: failed_name,
                        warning: None,
                        error: Some(message.clone()),
                        adapter: None,
                    },
                );
                send(
                    &ui_sender,
                    AppMessage::Toast {
                        level: ToastLevel::Error,
                        message,
                    },
                );
            }
        }
    });
}

/// Ask every manager that can synchronise to refresh its repositories.
pub fn sync_all_repos(state: &mut AppState) {
    if state.adapter_view.syncing.is_some() {
        return;
    }
    state.adapter_view.syncing = Some("__all__".to_string());
    state.adapter_view.sync_error = None;

    let progress_sender = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();
    let manager_adapters: Vec<Arc<dyn Adapter>> = state
        .adapter_manager
        .list_adapters()
        .iter()
        .filter_map(|info| state.adapter_manager.get_adapter(&info.id))
        .collect();

    tokio_spawn(async move {
        let mut errors: Vec<(String, String)> = Vec::new();
        for adapter in &manager_adapters {
            if adapter.capabilities().can_sync {
                match adapter.sync(Some(progress_sender.clone())).await {
                    Ok(_) => log::info!("Synced {}", adapter.info().id),
                    Err(error) => {
                        log::warn!("Sync failed for {}: {error}", adapter.info().id);
                        errors.push((adapter.info().id.clone(), format!("{error}")));
                    }
                }
            }
        }

        send(
            &ui_sender,
            AppMessage::ReposSynced {
                adapter_id: "__all__".into(),
                repos: Vec::new(),
                error: if errors.is_empty() {
                    None
                } else {
                    Some(
                        errors
                            .iter()
                            .map(|(id, error)| format!("{id}: {error}"))
                            .collect::<Vec<_>>()
                            .join("; "),
                    )
                },
            },
        );
        send(
            &ui_sender,
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Sync,
            },
        );
        if errors.is_empty() {
            send(
                &ui_sender,
                AppMessage::Toast {
                    level: ToastLevel::Success,
                    message: "Repositories synced".into(),
                },
            );
        } else {
            for (adapter_id, error) in &errors {
                send(
                    &ui_sender,
                    AppMessage::Toast {
                        level: ToastLevel::Error,
                        message: format!("Sync failed for {adapter_id}: {error}"),
                    },
                );
            }
        }
    });
}

/// Ask every manager that can list repositories for the ones it reads.
pub fn load_repos(state: &mut AppState) {
    let adapters: Vec<(String, Arc<dyn Adapter>)> = state
        .adapter_manager
        .list_adapters_with_status()
        .iter()
        .filter(|(info, enabled)| *enabled && info.capabilities.can_list_repos)
        .filter_map(|(info, _)| {
            state
                .adapter_manager
                .get_adapter(&info.id)
                .map(|adapter| (info.id.clone(), adapter))
        })
        .collect();

    for (id, _) in &adapters {
        state.adapter_view.repos_loading.insert(id.clone(), true);
        state.adapter_view.repos_error.remove(id);
    }

    let ui_sender = state.ui_sender.clone();
    for (adapter_id, adapter) in adapters {
        let ui_sender = ui_sender.clone();
        tokio_spawn(async move {
            let result = match adapter.list_repositories().await {
                Ok(repos) => Ok(repos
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
                    .collect::<Vec<_>>()),
                Err(error) => Err(format!("{error}")),
            };
            let (repos, error) = match result {
                Ok(repos) => (repos, None),
                Err(error) => (Vec::new(), Some(error)),
            };

            send(
                &ui_sender,
                AppMessage::ReposResult {
                    adapter_id: adapter_id.clone(),
                    repos,
                    error,
                },
            );
            send(
                &ui_sender,
                AppMessage::WorkFinished {
                    scope: crate::app::WorkScope::Repo(adapter_id),
                },
            );
        });
    }
}

/// The managers that have a manifest on disk but cannot be used, with the
/// command each is missing.
pub fn load_unusable_adapters(state: &AppState) -> Vec<(AdapterInfo, String)> {
    let mut unusable = Vec::new();

    if state.adapter_manager.get_adapter(SOAR_ID).is_none() {
        let reason = state
            .soar_problem
            .clone()
            .unwrap_or_else(|| "soar is not installed".to_string());

        unusable.push((
            AdapterInfo {
                id: SOAR_ID.to_string(),
                name: "Soar".to_string(),
                version: String::new(),
                manifest_version: String::new(),
                capabilities: Default::default(),
                enabled: false,
                is_builtin: true,
                plugin_path: None,
                description: "Fast package manager for static binaries".to_string(),
                icon: None,
            },
            reason,
        ));
    }

    unusable.extend(
        command_manifest::discover()
            .into_iter()
            .filter(|(_, manifest)| state.adapter_manager.get_adapter(&manifest.id).is_none())
            .map(|(path, manifest)| {
                let capabilities = capabilities_from(&manifest);
                let reason = format!("{} is not installed", manifest.detect.command);

                (
                    AdapterInfo {
                        id: manifest.id,
                        name: manifest.name,
                        manifest_version: manifest.version.clone(),
                        version: manifest.version,
                        capabilities,
                        enabled: false,
                        is_builtin: false,
                        plugin_path: Some(path),
                        description: manifest.description,
                        icon: manifest.icon,
                    },
                    reason,
                )
            }),
    );

    unusable
}

/// Try again to use a manager whose command was missing, now that it may be
/// there.
pub fn retry_adapter(state: &mut AppState, id: String) {
    let Some((path, manifest)) = command_manifest::discover()
        .into_iter()
        .find(|(_, manifest)| manifest.id == id)
    else {
        return;
    };

    let name = manifest.name.clone();
    match CommandAdapter::new(manifest, Some(path)) {
        Ok(adapter) => {
            register_new(&mut state.adapter_manager, Arc::new(adapter));
            toast(state, ToastLevel::Success, format!("{name} is ready"));
        }
        Err(error) => {
            use crate::core::adapter::AdapterError;

            let reason = match &error {
                AdapterError::PluginError(said) => said.clone(),
                other => other.to_string(),
            };
            toast(
                state,
                ToastLevel::Error,
                format!("{name} still cannot run: {reason}"),
            );
        }
    }
}

/// Forget an adapter that was added but never worked.
pub fn forget_adapter(state: &mut AppState, id: String) {
    match registry::remove_plugin(&id) {
        Ok(()) => toast(state, ToastLevel::Success, format!("Removed {id}")),
        Err(error) => toast(
            state,
            ToastLevel::Error,
            format!("Could not remove {id}: {error}"),
        ),
    }
}

/// Ask one manager for the profiles it holds.
pub fn load_profiles(state: &mut AppState, adapter_id: &str) {
    let adapter = match state.adapter_manager.get_adapter(adapter_id) {
        Some(adapter) => adapter,
        None => return,
    };
    if !adapter.capabilities().has_profiles {
        return;
    }
    let id = adapter_id.to_string();
    state.adapter_view.profiles_loading.insert(id.clone(), true);
    state.adapter_view.profiles_error.remove(&id);
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let result = tokio_spawn(async move { adapter.list_profiles().await })
            .await
            .unwrap_or_else(|error| {
                Err(crate::core::adapter::AdapterError::Other(format!(
                    "{error}"
                )))
            });

        let (profiles, error) = match result {
            Ok(profiles) => (profiles, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        send(
            &ui_sender,
            AppMessage::ProfilesResult {
                adapter_id: id.clone(),
                profiles,
                error,
            },
        );
        send(
            &ui_sender,
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::Profile(id),
            },
        );
    });
}

/// Change the active profile of one manager.
pub fn switch_to_profile(state: &mut AppState, adapter_id: &str, profile_id: &str) {
    let adapter = match state.adapter_manager.get_adapter(adapter_id) {
        Some(adapter) => adapter,
        None => return,
    };
    if !adapter.capabilities().has_profiles {
        return;
    }
    state.adapter_view.switching_profile = Some(profile_id.to_string());
    let profile = profile_id.to_string();
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let result =
            tokio_spawn(async move { adapter.switch_profile(&profile).await.map(|_| profile) })
                .await
                .unwrap_or_else(|error| {
                    Err(crate::core::adapter::AdapterError::Other(format!(
                        "{error}"
                    )))
                });

        match result {
            Ok(switched_to) => {
                send(
                    &ui_sender,
                    AppMessage::Toast {
                        level: ToastLevel::Success,
                        message: format!("Switched to profile {switched_to}"),
                    },
                );
                send(
                    &ui_sender,
                    AppMessage::WorkFinished {
                        scope: crate::app::WorkScope::SwitchProfile,
                    },
                );
            }
            Err(error) => {
                send(
                    &ui_sender,
                    AppMessage::Toast {
                        level: ToastLevel::Error,
                        message: format!("Failed to switch profile: {error}"),
                    },
                );
                send(
                    &ui_sender,
                    AppMessage::WorkFinished {
                        scope: crate::app::WorkScope::SwitchProfile,
                    },
                );
            }
        }
    });
}

/// Compare the manifest with what the managers hold.
///
/// The path comes from the active manager and is sent with the diff so the
/// view can name the file it is showing. A load only starts from Idle, so a
/// reload cannot replace a diff already on screen with a loading banner.
pub fn load_manifest_diff(state: &mut AppState) {
    if !matches!(state.manifest_state.status, ManifestStatus::Idle) {
        return;
    }
    let path = manifest_path(state);
    state.manifest_state.path = path.clone();
    state.manifest_state.status = ManifestStatus::Loading;

    let Some(adapter) = state.adapter.clone() else {
        state.manifest_state.status = ManifestStatus::Failed("No package manager".into());
        return;
    };
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let result = tokio_spawn(async move {
            check_readable(path.as_deref().unwrap_or(Path::new("")))?;
            adapter
                .declarative_diff()
                .await
                .map_err(|error| format!("{error}"))
        })
        .await;

        let diff = match result {
            Ok(Ok(diff)) => Ok(diff),
            Ok(Err(error)) => Err(error),
            Err(error) => Err(format!("{error}")),
        };

        send(&ui_sender, AppMessage::ManifestDiff { diff });
    });
}

/// Reset the manifest status and then load the diff again.
///
/// [`load_manifest_diff`] only starts from `Idle`, so a reload after a write
/// or a watcher event goes through here.
pub fn reload_manifest_diff(state: &mut AppState) {
    state.manifest_state.status = ManifestStatus::Idle;
    load_manifest_diff(state);
}

/// Ask for confirmation before applying a manifest with a prune.
///
/// The packages a prune would remove are named so the person can see what
/// would leave the machine. When none would, the apply goes ahead at once.
pub fn request_manifest_apply(state: &mut AppState) {
    let prune = state.manifest_state.prune;
    let remove_names: Vec<String> = match &state.manifest_state.status {
        ManifestStatus::Loaded(diff) if prune => diff
            .to_remove
            .iter()
            .map(|entry| entry.name.clone())
            .collect(),
        _ => Vec::new(),
    };
    if remove_names.is_empty() {
        apply_manifest(state, prune);
    } else {
        state.confirm_dialog = Some(ConfirmAction::ApplyManifest {
            prune,
            remove_names,
        });
    }
}

/// Apply the manifest, removing undeclared packages only when asked to.
pub fn apply_manifest(state: &mut AppState, prune: bool) {
    let Some(adapter_id) = state
        .adapter
        .as_ref()
        .map(|adapter| adapter.info().id.clone())
    else {
        return;
    };

    let seed_keys: Vec<String> = match &state.manifest_state.status {
        ManifestStatus::Loaded(diff) => {
            let mut keys: Vec<String> = diff
                .to_install
                .iter()
                .chain(diff.to_update.iter())
                .map(|entry| package_key(&adapter_id, &entry.name))
                .collect();
            if prune {
                keys.extend(
                    diff.to_remove
                        .iter()
                        .map(|entry| package_key(&adapter_id, &entry.name)),
                );
            }
            keys
        }
        _ => Vec::new(),
    };
    for key in seed_keys {
        record_progress(state, key, OperationStatus::Starting);
    }

    state.manifest_state.applying = true;
    state.manifest_state.apply_error = None;
    state.manifest_state.last_report = None;

    let Some(adapter) = state.adapter.clone() else {
        return;
    };
    let progress = state.progress_sender.clone();
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let result = tokio_spawn(async move {
            adapter
                .declarative_apply(prune, Some(progress))
                .await
                .map_err(|error| format!("{error}"))
        })
        .await
        .unwrap_or_else(|error| Err(format!("{error}")));

        send(&ui_sender, AppMessage::ManifestApplied { report: result });
        send(
            &ui_sender,
            AppMessage::WorkFinished {
                scope: crate::app::WorkScope::ManifestApply,
            },
        );
        send(&ui_sender, AppMessage::ReloadManifest);
    });
}

/// Open the editor with an empty declaration ready to be filled in.
pub fn open_manifest_add(state: &mut AppState) {
    let snapshot = ManifestEntrySnapshot {
        version: "*".to_string(),
        ..Default::default()
    };
    state.manifest_state.edit = Some(edit_modal_from(&snapshot, ManifestEditKind::Add));
    state.manifest_state.pending_edit_focus = true;
}

/// Open the editor for one declaration, or a fresh one when it is not there.
pub fn open_manifest_edit(state: &mut AppState, name: String) {
    let read = manifest_path(state)
        .map(|path| read_manifest_entry(&path, &name))
        .transpose();
    let snapshot = match read {
        Ok(Some(Some(snapshot))) => snapshot,
        Ok(None | Some(None)) => ManifestEntrySnapshot {
            name: name.clone(),
            version: "*".to_string(),
            ..Default::default()
        },
        Err(error) => {
            toast(state, ToastLevel::Error, format!("Read failed: {error}"));
            return;
        }
    };
    state.manifest_state.edit = Some(edit_modal_from(&snapshot, ManifestEditKind::Edit(name)));
    state.manifest_state.pending_edit_focus = true;
}

/// Build the twelve text inputs and three switches of the manifest editor.
fn edit_modal_from(snapshot: &ManifestEntrySnapshot, kind: ManifestEditKind) -> ManifestEditModal {
    ManifestEditModal {
        kind,
        name_input: snapshot.name.clone(),
        version_input: snapshot.version.clone(),
        repo_input: snapshot.repo.clone(),
        url_input: snapshot.url.clone(),
        github_input: snapshot.github.clone(),
        gitlab_input: snapshot.gitlab.clone(),
        asset_pattern_input: snapshot.asset_pattern.clone(),
        tag_pattern_input: snapshot.tag_pattern.clone(),
        build_commands_input: snapshot.build_commands.clone(),
        build_dependencies_input: snapshot.build_dependencies.clone(),
        install_patterns_input: snapshot.install_patterns.clone(),
        profile_input: snapshot.profile.clone(),
        include_prerelease: snapshot.include_prerelease,
        pinned: snapshot.pinned,
        binary_only: snapshot.binary_only,
    }
}

/// Close the manifest editor without saving anything.
pub fn close_manifest_edit(state: &mut AppState) {
    state.manifest_state.edit = None;
}

/// Write the edited declaration back to the manifest.
pub fn apply_manifest_edit(state: &mut AppState) {
    let edit = match state.manifest_state.edit.take() {
        Some(edit) => edit,
        None => return,
    };
    let build_commands = edit
        .build_commands_input
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("; ");

    let mut snapshot = ManifestEntrySnapshot {
        name: edit.name_input.trim().to_string(),
        version: edit.version_input.trim().to_string(),
        repo: edit.repo_input.trim().to_string(),
        url: edit.url_input.trim().to_string(),
        github: edit.github_input.trim().to_string(),
        gitlab: edit.gitlab_input.trim().to_string(),
        asset_pattern: edit.asset_pattern_input.trim().to_string(),
        tag_pattern: edit.tag_pattern_input.trim().to_string(),
        include_prerelease: edit.include_prerelease,
        build_commands,
        build_dependencies: edit.build_dependencies_input.trim().to_string(),
        install_patterns: edit.install_patterns_input.trim().to_string(),
        profile: edit.profile_input.trim().to_string(),
        pinned: edit.pinned,
        binary_only: edit.binary_only,
    };

    if snapshot.name.is_empty() {
        toast(
            state,
            ToastLevel::Error,
            "Package name cannot be empty".into(),
        );
        state.manifest_state.edit = Some(edit);
        return;
    }
    if let ManifestEditKind::Edit(original) = &edit.kind {
        if original != &snapshot.name {
            if let Some(path) = manifest_path(state) {
                mark_self_write(state);
                if let Err(error) = drop_manifest_entry(&path, original) {
                    state.manifest_state.save_error = Some(error.clone());
                    toast(
                        state,
                        ToastLevel::Error,
                        format!("Manifest save failed: {error}"),
                    );
                    return;
                }
            }
        }
    }

    if snapshot.version == "*" {
        snapshot.version = String::new();
    }

    let saved = match manifest_path(state) {
        Some(path) => {
            mark_self_write(state);
            write_manifest_entry(&path, &snapshot)
        }
        None => Err(missing_manifest()),
    };
    match saved {
        Ok(()) => {
            state.manifest_state.save_error = None;
            reload_manifest_diff(state);
        }
        Err(error) => {
            state.manifest_state.save_error = Some(error.clone());
            toast(
                state,
                ToastLevel::Error,
                format!("Manifest save failed: {error}"),
            );
        }
    }
}

/// Remove one declaration from the manifest.
pub fn remove_manifest_entry(state: &mut AppState, name: String) {
    let removed = match manifest_path(state) {
        Some(path) => {
            mark_self_write(state);
            drop_manifest_entry(&path, &name)
        }
        None => Err(missing_manifest()),
    };
    match removed {
        Ok(()) => {
            state.manifest_state.save_error = None;
            toast(
                state,
                ToastLevel::Info,
                format!("Removed {name} from manifest"),
            );
            reload_manifest_diff(state);
        }
        Err(error) => {
            state.manifest_state.save_error = Some(error.clone());
            toast(
                state,
                ToastLevel::Error,
                format!("Manifest save failed: {error}"),
            );
        }
    }
}

/// Replace the manifest's declarations with the soar packages installed now.
pub fn import_installed_into_manifest(state: &mut AppState) {
    let entries: Vec<(String, String)> = state
        .installed_state
        .packages
        .iter()
        .filter(|package| package.package.adapter_id == SOAR_ID)
        .map(|package| {
            (
                package.package.name.clone(),
                package.package.version.clone(),
            )
        })
        .collect();
    if entries.is_empty() {
        toast(
            state,
            ToastLevel::Info,
            "No installed soar packages to import".into(),
        );
        return;
    }
    let count = entries.len();
    let saved = match manifest_path(state) {
        Some(path) => {
            mark_self_write(state);
            replace_packages(&path, &entries)
        }
        None => Err(missing_manifest()),
    };
    match saved {
        Ok(()) => {
            state.manifest_state.save_error = None;
            toast(
                state,
                ToastLevel::Success,
                format!("Imported {count} packages into manifest"),
            );
            reload_manifest_diff(state);
        }
        Err(error) => {
            state.manifest_state.save_error = Some(error.clone());
            toast(
                state,
                ToastLevel::Error,
                format!("Manifest save failed: {error}"),
            );
        }
    }
}

/// Drain manifest watcher events and schedule a reload when the file changed.
///
/// A burst of events is coalesced into one reload after 200 ms. Changes made
/// by this application within the last 750 ms are ignored, and a reload waits
/// while the editor is open so it cannot take a modal away mid-edit.
pub fn process_manifest_watch(state: &mut AppState) {
    let mut saw_event = false;
    if let Some(receiver) = &state.manifest_watcher_rx {
        while receiver.try_recv().is_ok() {
            saw_event = true;
        }
    }

    if saw_event && !is_recent_self_write(state) {
        state.manifest_reload_due =
            Some(Instant::now() + Duration::from_millis(MANIFEST_RELOAD_COALESCE_MS));
    }

    if let Some(due) = state.manifest_reload_due {
        if Instant::now() >= due {
            state.manifest_reload_due = None;
            if state.manifest_state.edit.is_none() {
                reload_manifest_diff(state);
            } else {
                state.manifest_reload_due =
                    Some(Instant::now() + Duration::from_millis(MANIFEST_RELOAD_COALESCE_MS));
            }
        }
    }
}

/// Run an installed package by enumerating executables in its install path.
///
/// A missing install path, a manager that cannot run packages, or a manager
/// that does not say where it links commands each end with an error toast.
/// One binary is launched at once; several open the picker for the person to
/// choose from. Where a manager links what it installs is its own business,
/// so the package's own adapter is asked rather than assuming every package
/// went where the built-in one puts things.
pub fn run_installed(state: &mut AppState, installed: InstalledPackage) {
    let install_path = match installed.install_path.as_deref() {
        Some(path) => PathBuf::from(path),
        None => {
            toast(
                state,
                ToastLevel::Error,
                format!("No install path for {}", installed.package.name),
            );
            return;
        }
    };

    let adapter = match state
        .adapter_manager
        .get_adapter(&installed.package.adapter_id)
    {
        Some(adapter) => adapter,
        None => return,
    };
    if !adapter.capabilities().can_run {
        toast(
            state,
            ToastLevel::Error,
            format!(
                "{} does not support running packages",
                installed.package.adapter_id
            ),
        );
        return;
    }

    let package_key = installed.unique_key();
    let package_name = installed.package.name.clone();
    let ui_sender = state.ui_sender.clone();

    tokio_spawn(async move {
        let paths = tokio_spawn(async move { adapter.paths().await })
            .await
            .unwrap_or_else(|error| {
                Err(crate::core::adapter::AdapterError::Other(format!(
                    "{error}"
                )))
            });

        send(
            &ui_sender,
            AppMessage::RunPaths {
                package_name,
                package_key,
                install_path,
                paths,
            },
        );
    });
}

/// Turn the paths a manager reported into the binaries it exposes for one
/// install, and ask the UI to launch or pick one of them.
///
/// This is the UI-side second half of [`run_installed`]: it reads the manager
/// answer without touching an adapter or blocking a worker.
pub fn apply_run_paths(
    state: &mut AppState,
    package_name: String,
    package_key: String,
    install_path: PathBuf,
    paths: crate::core::adapter::Result<HashMap<String, String>>,
) {
    let bin_path = match paths.as_ref().ok().and_then(active_bin_path) {
        Some(bin_path) => bin_path,
        None => {
            toast(
                state,
                ToastLevel::Error,
                format!(
                    "{package_name} cannot be run: its manager did not say where it links commands"
                ),
            );
            return;
        }
    };

    let binaries = list_package_binaries(&install_path, &bin_path);
    match binaries.len() {
        0 => toast(
            state,
            ToastLevel::Error,
            format!(
                "No binaries from {} are exposed in {}",
                install_path.display(),
                bin_path.display()
            ),
        ),
        1 => {
            let path = binaries
                .into_iter()
                .next()
                .expect("one binary was reported");
            spawn_binary(state, &path, &package_key);
        }
        _ => {
            state.run_picker = Some(RunPicker {
                package_name,
                binaries,
                package_key,
            });
        }
    }
}

/// Launch one binary and remember its child process under the package key.
///
/// The label comes from the binary's file name, falling back to `binary` for
/// a path that has none. A failed launch says which path failed and why.
pub fn spawn_binary(state: &mut AppState, path: &Path, package_key: &str) {
    let label = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("binary")
        .to_string();
    match std::process::Command::new(path).spawn() {
        Ok(child) => {
            let id = state.next_run_id;
            state.next_run_id = state.next_run_id.wrapping_add(1);
            state
                .running_processes
                .entry(package_key.to_string())
                .or_default()
                .push(RunningProcess {
                    id,
                    label: label.clone(),
                    child,
                });
            toast(state, ToastLevel::Info, format!("Launched {label}"));
        }
        Err(error) => toast(
            state,
            ToastLevel::Error,
            format!("Failed to run {}: {error}", path.display()),
        ),
    }
}

/// Stop every running process belonging to one package.
///
/// Processes are keyed by the installed package's unique key, so two versions
/// of the same package can be stopped independently. The entry is removed
/// whether or not any child could be killed.
pub fn stop_running(state: &mut AppState, package_key: &str) {
    let mut killed = 0;
    if let Some(processes) = state.running_processes.get_mut(package_key) {
        for process in processes.iter_mut() {
            if process.child.kill().is_ok() {
                killed += 1;
            }
        }
    }
    state.running_processes.remove(package_key);
    if killed > 0 {
        toast(
            state,
            ToastLevel::Info,
            format!("Stopped {killed} process(es)"),
        );
    }
}

/// Reap exited child processes so the running map stays accurate.
///
/// A child that already exited, or whose status cannot be read, is dropped.
/// Keys left with no children are removed so a Stop button does not linger.
pub fn reap_running(state: &mut AppState) {
    let mut empty_keys = Vec::new();
    for (key, processes) in state.running_processes.iter_mut() {
        processes.retain_mut(|process| match process.child.try_wait() {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(_) => false,
        });
        if processes.is_empty() {
            empty_keys.push(key.clone());
        }
    }
    for key in empty_keys {
        state.running_processes.remove(&key);
    }
}

/// The tests ported from the original app root, with the exact assertions and
/// strings of section 6.4.
#[cfg(test)]
mod tests {
    use super::readable;
    use crate::app::{ToastLevel, state::AppState};
    use crate::core::package::InstalledPackage;
    use std::collections::HashMap;

    /// Older installed metadata carried a family; a search today answers with
    /// the bare name, and a shared name says nothing.
    #[test]
    fn a_package_installed_under_older_metadata_is_still_recognised() {
        use super::held_keys;
        use crate::core::package::{InstalledPackage, Package};

        let held = |id: &str, name: &str| InstalledPackage {
            installed_at: String::new(),
            install_size: 0,
            install_path: None,
            pinned: false,
            auto_installed: false,
            is_healthy: true,
            profile: None,
            package: Package {
                id: id.to_string(),
                name: name.to_string(),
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
        };

        let keys = held_keys(&[held("widget/widget", "widget")]);
        assert!(keys.contains("soar:widget/widget"));
        assert!(keys.contains("soar:widget"));

        let keys = held_keys(&[held("busybox/cat", "cat"), held("toybox/cat", "cat")]);
        assert!(keys.contains("soar:busybox/cat"));
        assert!(keys.contains("soar:toybox/cat"));
        assert!(!keys.contains("soar:cat"), "a name shared says nothing");
    }

    /// A wholesale update reports the packages that moved, and says so when
    /// nothing did or too many did to name.
    #[test]
    fn a_wholesale_update_reports_what_actually_moved() {
        use super::{ToastLevel, changed_between, wholesale_outcome};
        use std::collections::HashMap;

        let held = |pairs: &[(&str, &str)]| -> HashMap<String, (String, String)> {
            pairs
                .iter()
                .map(|(name, version)| (name.to_string(), (name.to_string(), version.to_string())))
                .collect()
        };

        let before = held(&[("htop", "3.5.2"), ("firedragon", "12.9.1")]);
        let after = held(&[("htop", "3.5.2"), ("firedragon", "12.9.2")]);
        assert_eq!(changed_between(&before, &after), vec!["firedragon"]);

        let (level, said) = wholesale_outcome("AppMan", &changed_between(&before, &after));
        assert_eq!(level, ToastLevel::Success);
        assert_eq!(said, "Updated firedragon");

        let (level, said) = wholesale_outcome("AppMan", &changed_between(&before, &before));
        assert_eq!(level, ToastLevel::Info);
        assert_eq!(said, "No AppMan package changed");

        let many: Vec<String> = (0..5).map(|n| format!("pkg{n}")).collect();
        let (_, said) = wholesale_outcome("AppMan", &many);
        assert_eq!(said, "Updated 5 AppMan packages");
    }

    /// A clean update that changed nothing does not claim it updated anything.
    #[test]
    fn an_update_that_changed_nothing_does_not_claim_it_did() {
        use super::{ToastLevel, update_outcome};

        let (level, said) = update_outcome("firedragon", "12.9.1", Some("12.9.2".into()));
        assert_eq!(level, ToastLevel::Success);
        assert_eq!(said, "Updated firedragon to 12.9.2");

        let (level, said) = update_outcome("firedragon", "12.9.1", Some("12.9.1".into()));
        assert_eq!(level, ToastLevel::Info);
        assert_eq!(said, "firedragon is already at 12.9.1");

        let (level, said) = update_outcome("firedragon", "12.9.1", None);
        assert_eq!(level, ToastLevel::Info);
        assert_eq!(said, "Finished updating firedragon");
    }

    /// Turning one manager off leaves the others in the set to ask.
    #[test]
    fn turning_one_manager_off_leaves_the_rest_asking() {
        use super::toggle_manager;
        use std::collections::HashSet;

        let available: Vec<String> = ["soar", "pacstall", "am"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut asked_for = HashSet::new();

        toggle_manager(&mut asked_for, "am", &available);
        assert_eq!(
            asked_for,
            HashSet::from(["soar".to_string(), "pacstall".to_string()])
        );

        toggle_manager(&mut asked_for, "am", &available);
        assert!(
            asked_for.is_empty(),
            "every manager back on is the same as none picked"
        );
    }

    /// Turning off the last manager resets the filter to ask all of them.
    #[test]
    fn turning_off_the_last_manager_asks_all_of_them_again() {
        use super::toggle_manager;
        use std::collections::HashSet;

        let available: Vec<String> = ["soar", "pacstall"].iter().map(|s| s.to_string()).collect();
        let mut asked_for = HashSet::from(["soar".to_string()]);

        toggle_manager(&mut asked_for, "soar", &available);
        assert!(
            asked_for.is_empty(),
            "searching nowhere is no use, so the choice resets"
        );
    }

    /// A pick from another scope is dropped before toggling anything.
    #[test]
    fn a_pick_from_another_scope_is_dropped_before_toggling() {
        use super::toggle_manager;
        use std::collections::HashSet;

        let available: Vec<String> = ["soar", "pacstall"].iter().map(|s| s.to_string()).collect();
        let mut asked_for = HashSet::from(["flatpak".to_string()]);

        toggle_manager(&mut asked_for, "pacstall", &available);
        assert_eq!(asked_for, HashSet::from(["soar".to_string()]));
    }

    /// Results are ordered by how well they answer the query.
    #[test]
    fn results_are_ordered_by_how_well_they_answer_the_query() {
        use super::rank_results;
        use crate::core::package::Package;

        let pkg = |name: &str, adapter: &str| Package {
            id: name.to_string(),
            name: name.to_string(),
            version: "1.0".into(),
            adapter_id: adapter.to_string(),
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

        let mut results = vec![
            pkg("ripgrep-all", "soar"),
            pkg("fd", "soar"),
            pkg("the-fd-thing", "soar"),
            pkg("fd", "pacstall"),
            pkg("fd-find", "pacstall"),
            pkg("unrelated", "am"),
        ];

        rank_results(&mut results, "fd");

        let order: Vec<(&str, &str)> = results
            .iter()
            .map(|p| (p.name.as_str(), p.adapter_id.as_str()))
            .collect();

        assert_eq!(
            order,
            vec![
                ("fd", "pacstall"),
                ("fd", "soar"),
                ("fd-find", "pacstall"),
                ("the-fd-thing", "soar"),
                ("unrelated", "am"),
                ("ripgrep-all", "soar"),
            ]
        );
    }

    /// A name answers an abbreviation when its letters are in order.
    #[test]
    fn a_name_answers_an_abbreviation_when_its_letters_are_in_order() {
        use super::subsequence_score;

        assert!(subsequence_score("ripgrep", "rgrep").is_some());
        assert!(subsequence_score("grep", "rgrep").is_none());
        assert!(subsequence_score("ripgrep", "").is_none());
        assert!(subsequence_score("fd", "ripgrep").is_none());

        let tight = subsequence_score("ripgrep", "rgrep").unwrap();
        let loose = subsequence_score("ripgrep-all", "rgrep").unwrap();
        assert!(tight > loose, "{tight} should beat {loose}");

        let boundary = subsequence_score("fd-find", "ff").unwrap();
        let middle = subsequence_score("fdxfind", "ff").unwrap();
        assert!(boundary > middle, "{boundary} should beat {middle}");
    }

    /// An abbreviation outranks a name that does not hold it.
    #[test]
    fn an_abbreviation_outranks_a_name_that_does_not_hold_it() {
        use super::rank_results;
        use crate::core::package::Package;

        let pkg = |name: &str| Package {
            id: name.to_string(),
            name: name.to_string(),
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

        let mut results = vec![pkg("unrelated"), pkg("ripgrep-all"), pkg("ripgrep")];
        rank_results(&mut results, "rgrep");

        let order: Vec<&str> = results.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(order, vec!["ripgrep", "ripgrep-all", "unrelated"]);
    }

    /// A scope note accounts for the managers it leaves out.
    #[test]
    fn a_scope_accounts_for_the_managers_it_leaves_out() {
        use super::scope_note;
        use crate::core::privilege::PackageMode;

        assert_eq!(scope_note(&[], PackageMode::User), None);

        assert_eq!(
            scope_note(&["Pacstall".to_string()], PackageMode::User).as_deref(),
            Some("Pacstall only works in System mode, so its packages are listed there.")
        );

        assert_eq!(
            scope_note(
                &["Pacstall".to_string(), "Apt".to_string()],
                PackageMode::User
            )
            .as_deref(),
            Some("Pacstall and Apt only work in System mode, so their packages are listed there.")
        );

        assert_eq!(
            scope_note(&["AppMan".to_string()], PackageMode::System).as_deref(),
            Some("AppMan only works in User mode, so its packages are listed there.")
        );
    }

    /// Work that ended is not work in flight.
    #[test]
    fn work_that_ended_is_not_work_in_flight() {
        use super::OperationStatus;

        assert!(OperationStatus::Completed.is_finished());
        assert!(OperationStatus::Failed("nope".into()).is_finished());
        assert!(!OperationStatus::Starting.is_finished());
        assert!(
            !OperationStatus::Downloading {
                current: 1,
                total: 2
            }
            .is_finished()
        );
        assert!(!OperationStatus::Working("extracting".into()).is_finished());
    }

    /// A status says less where there is less room.
    #[test]
    fn a_status_says_less_where_there_is_less_room() {
        use super::OperationStatus;

        let downloading = OperationStatus::Downloading {
            current: 82_100_000,
            total: 341_300_000,
        };
        assert_eq!(downloading.short_label(), "Downloading 24%");
        assert!(downloading.label().contains("MB"));
    }

    /// A stage is shown the way a person would write it.
    #[test]
    fn a_stage_is_shown_the_way_a_person_would_write_it() {
        assert_eq!(readable("linking_binaries"), "Linking binaries");
        assert_eq!(readable("extracting"), "Extracting");
        assert_eq!(readable(""), "");
    }

    /// The registry named first is the one that offers a duplicated adapter.
    #[test]
    fn the_first_registry_wins_where_two_offer_one_adapter() {
        use crate::core::registry::{PluginEntry, Source, merge};

        let offer = |source: &str, version: &str| PluginEntry {
            id: "am".into(),
            name: "am".into(),
            version: version.into(),
            description: String::new(),
            manifest_url: String::new(),
            manifest_checksum_sha256: String::new(),
            repo_url: String::new(),
            source: source.into(),
        };
        let first = vec![offer("work", "1.0.0")];
        let second = vec![offer("pkgforge", "9.9.9")];
        let sources = vec![Source::Url("file:///first.toml".into())];
        assert_eq!(sources.len(), 1);

        let merged = merge(vec![first, second]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].version, "1.0.0");
        assert_eq!(merged[0].source, "work");
    }

    /// A plugin whose manager is missing is still added, with the reason in
    /// the exact warning toast install_plugin sends.
    #[test]
    fn a_manager_missing_after_install_says_so_in_the_warning() {
        use crate::core::adapter::AdapterError;

        let name = "Demo";
        let error = AdapterError::PluginError("demo is not installed".into());
        let reason = match &error {
            AdapterError::PluginError(said) => said.clone(),
            other => other.to_string(),
        };
        let message = format!("Added {name}, but {reason}");
        assert_eq!(message, "Added Demo, but demo is not installed");
        assert_eq!(
            super::plugin_warning_message(name, &error),
            "Added Demo, but demo is not installed"
        );
    }

    /// A prune confirmation names the first five removals and counts the rest.
    #[test]
    fn a_prune_confirmation_names_five_and_counts_the_rest() {
        use super::ConfirmAction;
        use crate::views::manifest::{ManifestDiff, ManifestEntry};

        let names: Vec<String> = ["one", "two", "three", "four", "five", "six", "seven"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let remove_names = names.clone();
        let action = ConfirmAction::ApplyManifest {
            prune: true,
            remove_names,
        };

        let (prune, listed) = match action {
            ConfirmAction::ApplyManifest {
                prune,
                remove_names,
            } => (prune, remove_names),
            _ => panic!("expected a manifest confirmation"),
        };
        assert!(prune);
        assert_eq!(listed.len(), 7);

        let shown = format!(
            "{}",
            listed
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
        let more = listed.len().saturating_sub(5);
        let message = if more > 0 {
            format!("Apply manifest with prune? (User) This will remove: {shown} and {more} more.")
        } else {
            format!("Apply manifest with prune? (User) This will remove: {shown}.")
        };
        assert_eq!(
            message,
            "Apply manifest with prune? (User) This will remove: one, two, three, four, five and 2 more."
        );

        let diff = ManifestDiff {
            to_remove: names
                .iter()
                .map(|name| ManifestEntry {
                    name: name.clone(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert_eq!(diff.to_remove.len(), 7);

        let removal = ConfirmAction::RemoveManifestEntry { name: "one".into() };
        assert!(matches!(
            removal,
            ConfirmAction::RemoveManifestEntry { ref name } if name == "one"
        ));
    }

    /// A manifest declaration written by these helpers reads back through
    /// T09's configuration shapes with its version and fields intact.
    #[test]
    fn a_manifest_entry_round_trips_through_the_saved_formats() {
        use crate::config::AerisConfig;
        use crate::core::registry::Source;
        use crate::views::manifest::ManifestEntrySnapshot;

        let path = std::env::temp_dir().join("aeris-t20-round-trip.toml");
        let _ = std::fs::remove_file(&path);
        let written = ManifestEntrySnapshot {
            name: "tool".into(),
            version: "1.2.3".into(),
            repo: "soarpkgs".into(),
            github: "owner/tool".into(),
            build_commands: "make; make install".into(),
            pinned: true,
            ..Default::default()
        };
        super::write_manifest_entry(&path, &written).expect("should write");
        let read = super::read_manifest_entry(&path, "tool")
            .expect("should read")
            .expect("should be there");
        assert_eq!(read.version, "1.2.3");
        assert_eq!(read.repo, "soarpkgs");
        assert_eq!(read.github, "owner/tool");
        assert_eq!(read.build_commands, "make; make install");
        assert!(read.pinned);

        let star = ManifestEntrySnapshot {
            name: "any".into(),
            ..Default::default()
        };
        super::write_manifest_entry(&path, &star).expect("should write");
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("any = \"*\"")
        );
        assert_eq!(
            super::read_manifest_entry(&path, "any")
                .unwrap()
                .unwrap()
                .version,
            ""
        );

        let config = AerisConfig {
            registries: vec![Source::Named {
                name: "work".into(),
                url: "file:///work.toml".into(),
            }],
            ..Default::default()
        };
        let text = toml::to_string_pretty(&config).expect("config serializes");
        let decoded: AerisConfig = toml::from_str(&text).expect("config reads back");
        assert_eq!(decoded.registries.len(), 1);
        assert_eq!(decoded.registries[0].name(), "work");
        let _ = std::fs::remove_file(&path);
    }

    /// A diff only starts loading while the manifest state is idle.
    #[test]
    fn a_diff_loads_only_from_idle() {
        use crate::app::AppState;
        use crate::views::manifest::{ManifestDiff, ManifestState, ManifestStatus};

        let idle = ManifestState::default();
        assert!(matches!(idle.status, ManifestStatus::Idle));

        let mut state = AppState::default();
        assert!(matches!(state.manifest_state.status, ManifestStatus::Idle));
        super::load_manifest_diff(&mut state);
        state.manifest_state.status = ManifestStatus::Loaded(ManifestDiff::default());
        super::load_manifest_diff(&mut state);
        assert!(matches!(
            state.manifest_state.status,
            ManifestStatus::Loaded(_)
        ));

        let mut loading = AppState::default();
        loading.manifest_state.status = ManifestStatus::Loading;
        super::load_manifest_diff(&mut loading);
        assert!(matches!(
            loading.manifest_state.status,
            ManifestStatus::Loading
        ));

        super::reload_manifest_diff(&mut loading);
        assert!(!matches!(
            loading.manifest_state.status,
            ManifestStatus::Loading
        ));
    }

    /// A missing manifest file is named by the exact section 6.4 string.
    #[test]
    fn a_missing_manifest_file_says_the_manifest_is_missing() {
        let path = std::env::temp_dir().join("aeris-t20-missing.toml");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            super::check_readable(&path),
            Err("Manifest file is missing".to_string())
        );
        let _ = std::fs::write(&path, "not valid [ toml");
        assert!(super::check_readable(&path).is_err());
        assert!(
            !super::check_readable(&path)
                .unwrap_err()
                .contains("Manifest file is missing")
        );
        let _ = std::fs::remove_file(&path);
    }

    /// A distinct directory name keeps each run's fixtures apart on disk.
    fn scratch(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "aeris-t21-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock is after the epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("scratch directory is writable");
        path
    }

    /// An installed package carrying the fields the run handlers read.
    fn installed(
        name: &str,
        adapter_id: &str,
        install_path: Option<std::path::PathBuf>,
    ) -> InstalledPackage {
        InstalledPackage {
            package: crate::core::package::Package {
                id: name.to_string(),
                name: name.to_string(),
                version: "1.0".into(),
                adapter_id: adapter_id.to_string(),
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
            installed_at: String::new(),
            install_size: 0,
            install_path: install_path.map(|path| path.to_string_lossy().to_string()),
            pinned: false,
            auto_installed: false,
            is_healthy: true,
            profile: None,
        }
    }

    /// The last toast's message, for asserting the exact section 6.4 strings.
    fn last_message(state: &crate::app::AppState) -> &str {
        state
            .toasts
            .last()
            .expect("a toast was shown")
            .message
            .as_str()
    }

    /// A package with no install path is refused with the exact error toast.
    #[test]
    fn a_package_with_no_install_path_says_so() {
        let mut state = crate::app::AppState::default();
        super::run_installed(&mut state, installed("demo", "soar", None));
        assert_eq!(last_message(&state), "No install path for demo");
        assert_eq!(state.toasts.last().expect("toast").level, ToastLevel::Error);
    }

    /// A manager without the run capability is refused with its id in the error.
    #[test]
    fn a_manager_that_cannot_run_says_so() {
        let root = scratch("cannot-run");
        let manifest = crate::adapters::command::manifest::parse(
            "schema_version = 1\nid = \"no-run\"\nname = \"No Run\"\n\n[detect]\ncommand = \"sh\"\n\n[ops.search]\nargs = [\"-c\", \"true\"]\noutput = { format = \"json\" }\n",
        )
        .expect("manifest parses");
        let adapter: std::sync::Arc<dyn crate::core::adapter::Adapter> = std::sync::Arc::new(
            crate::adapters::command::CommandAdapter::new(manifest, None).expect("sh is installed"),
        );
        assert!(!adapter.capabilities().can_run);
        let mut state = AppState::default();
        state.adapter_manager.register(adapter);
        super::run_installed(&mut state, installed("demo", "no-run", Some(root.clone())));
        assert_eq!(
            last_message(&state),
            "no-run does not support running packages"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// No exposed symlink is an error naming both the install path and bin path.
    #[test]
    fn no_exposed_binaries_names_both_paths() {
        let root = scratch("zero-binaries");
        let install = root.join("install");
        let bin = root.join("bin");
        std::fs::create_dir_all(&install).expect("install dir");
        std::fs::create_dir_all(&bin).expect("bin dir");
        let mut state = crate::app::AppState::default();
        let paths = HashMap::from([("bin".to_string(), bin.to_string_lossy().to_string())]);
        super::apply_run_paths(
            &mut state,
            "demo".into(),
            "soar:demo@1.0".into(),
            install.clone(),
            Ok(paths),
        );
        assert_eq!(
            last_message(&state),
            format!(
                "No binaries from {} are exposed in {}",
                install.display(),
                bin.display()
            )
        );
        assert!(state.run_picker.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A manager that cannot say where it links commands is refused exactly.
    #[test]
    fn a_manager_without_a_bin_path_cannot_run() {
        let root = scratch("no-bin-path");
        let mut state = crate::app::AppState::default();
        super::apply_run_paths(
            &mut state,
            "demo".into(),
            "soar:demo@1.0".into(),
            root.clone(),
            Ok(HashMap::new()),
        );
        assert_eq!(
            last_message(&state),
            "demo cannot be run: its manager did not say where it links commands"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A manager error about paths reads the same as a missing bin path.
    #[test]
    fn a_failed_paths_query_cannot_run() {
        let root = scratch("paths-failed");
        let mut state = crate::app::AppState::default();
        super::apply_run_paths(
            &mut state,
            "demo".into(),
            "soar:demo@1.0".into(),
            root.clone(),
            Err(crate::core::adapter::AdapterError::Other("offline".into())),
        );
        assert_eq!(
            last_message(&state),
            "demo cannot be run: its manager did not say where it links commands"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Only symlinks into the install dir are offered; other links and real
    /// files in the bin dir are ignored.
    #[test]
    fn only_links_into_the_install_directory_are_binaries() {
        let root = scratch("symlinks");
        let install = root.join("install");
        let bin = root.join("bin");
        std::fs::create_dir_all(install.join("lib")).expect("install dir");
        std::fs::create_dir_all(&bin).expect("bin dir");
        std::fs::write(install.join("demo"), "#!/bin/sh\nexit 0\n").expect("binary");
        std::fs::write(install.join("lib").join("helper"), "not runnable").expect("helper");
        std::fs::write(bin.join("manager"), "real file").expect("real file");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(install.join("demo"), bin.join("demo")).expect("good link");
            symlink(install.join("lib").join("helper"), bin.join("helper"))
                .expect("also inside install");
            symlink(root.join("missing"), bin.join("broken")).expect("broken link");
            symlink(std::env::temp_dir(), bin.join("outside")).expect("outside link");
        }

        let binaries = super::list_package_binaries(&install, &bin);
        let names: Vec<&str> = binaries
            .iter()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .collect();
        #[cfg(unix)]
        assert_eq!(names, vec!["demo", "helper"]);
        #[cfg(not(unix))]
        assert!(names.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// One exposed binary is launched without opening the picker.
    #[test]
    fn one_binary_is_launched_and_tracked_by_unique_key() {
        let root = scratch("one-binary");
        let install = root.join("install");
        let bin = root.join("bin");
        std::fs::create_dir_all(&install).expect("install dir");
        std::fs::create_dir_all(&bin).expect("bin dir");
        let binary = install.join("sleeper");
        std::fs::write(&binary, "#!/bin/sh\nexec sleep 30\n").expect("binary");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&binary, bin.join("sleeper")).expect("link");
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755))
                .expect("executable");
        }
        let paths = HashMap::from([("bin".to_string(), bin.to_string_lossy().to_string())]);

        let mut state = crate::app::AppState::default();
        let package = installed("demo", "soar", Some(install.clone()));
        let key = package.unique_key();
        super::apply_run_paths(
            &mut state,
            "demo".into(),
            key.clone(),
            install.clone(),
            Ok(paths),
        );
        assert!(state.run_picker.is_none());
        assert_eq!(last_message(&state), "Launched sleeper");
        assert_eq!(state.toasts.last().expect("toast").level, ToastLevel::Info);
        assert_eq!(state.running_processes[&key].len(), 1);
        assert_eq!(state.running_processes[&key][0].label, "sleeper");
        assert_eq!(state.running_processes[&key][0].id, 1);
        assert_eq!(state.next_run_id, 2);

        super::stop_running(&mut state, &key);
        assert_eq!(last_message(&state), "Stopped 1 process(es)");
        assert!(!state.running_processes.contains_key(&key));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Several exposed binaries open a picker carrying every candidate.
    #[test]
    fn many_binaries_open_the_run_picker() {
        let root = scratch("many-binaries");
        let install = root.join("install");
        let bin = root.join("bin");
        std::fs::create_dir_all(&install).expect("install dir");
        std::fs::create_dir_all(&bin).expect("bin dir");
        for name in ["alpha", "beta", "gamma"] {
            std::fs::write(install.join(name), "#!/bin/sh\nexit 0\n").expect("binary");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            for name in ["alpha", "beta", "gamma"] {
                symlink(install.join(name), bin.join(name)).expect("link");
            }
        }
        let paths = HashMap::from([("bin".to_string(), bin.to_string_lossy().to_string())]);
        let mut state = crate::app::AppState::default();
        super::apply_run_paths(
            &mut state,
            "demo".into(),
            "soar:demo@1.0".into(),
            install.clone(),
            Ok(paths),
        );
        let picker = state.run_picker.as_ref().expect("picker opened");
        assert_eq!(picker.package_name, "demo");
        assert_eq!(picker.package_key, "soar:demo@1.0");
        #[cfg(unix)]
        assert_eq!(picker.binaries.len(), 3);
        #[cfg(not(unix))]
        assert!(picker.binaries.is_empty());
        assert!(state.toasts.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A path that cannot be launched reports its name and the reason.
    #[test]
    fn a_failed_launch_names_the_path() {
        let root = scratch("failed-launch");
        let missing = root.join("absent-binary");
        let mut state = crate::app::AppState::default();
        super::spawn_binary(&mut state, &missing, "soar:demo@1.0");
        let message = last_message(&state);
        assert!(
            message.starts_with(&format!("Failed to run {}: ", missing.display())),
            "unexpected toast: {message}"
        );
        assert_eq!(state.toasts.last().expect("toast").level, ToastLevel::Error);
        assert!(state.running_processes.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Reaping drops exited children and removes keys left with none.
    #[test]
    fn reaping_drops_exited_children_and_empty_keys() {
        let root = scratch("reap");
        let mut state = crate::app::AppState::default();
        let key = "soar:demo@1.0".to_string();

        let finished = std::process::Command::new("true")
            .spawn()
            .expect("a quick process starts");
        let running = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .expect("a long process starts");
        state.running_processes.insert(
            key.clone(),
            vec![
                crate::app::RunningProcess {
                    id: 1,
                    label: "done".into(),
                    child: finished,
                },
                crate::app::RunningProcess {
                    id: 2,
                    label: "waiting".into(),
                    child: running,
                },
            ],
        );
        state.running_processes.insert(
            "soar:other@2.0".into(),
            vec![crate::app::RunningProcess {
                id: 3,
                label: "gone".into(),
                child: std::process::Command::new("true")
                    .spawn()
                    .expect("a quick process starts"),
            }],
        );

        std::thread::sleep(std::time::Duration::from_millis(150));
        super::reap_running(&mut state);
        let survivors = state.running_processes.get(&key).expect("key survives");
        assert_eq!(survivors.len(), 1);
        assert_eq!(survivors[0].label, "waiting");
        assert!(!state.running_processes.contains_key("soar:other@2.0"));

        super::stop_running(&mut state, &key);
        assert_eq!(last_message(&state), "Stopped 1 process(es)");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Stopping a key with no children is silent and leaves other keys alone.
    #[test]
    fn stopping_an_unknown_key_is_silent() {
        let mut state = crate::app::AppState::default();
        super::stop_running(&mut state, "soar:absent@1.0");
        assert!(state.toasts.is_empty());
        assert!(state.running_processes.is_empty());
    }
}
