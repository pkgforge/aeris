//! The actions the application takes on its state and on the managers it
//! drives.
//!
//! Pure helpers settle the strings and orderings the views rely on. The async
//! handlers fan out over adapters on the shared runtime and hand their results
//! back to the UI through [`UiSender`], carrying the generation or request id
//! that lets a stale reply be discarded. They take `&mut AppState` in place of
//! GPUI's `cx` and `Entity`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use smudge::core::channel::{Closed, UiSender};
use smudge::core::reactive::Get;
use smudge::core::timer::{TimerHandle, after_cancellable};

use crate::core::adapter::{Adapter, package_key, progress_key};
use crate::core::adapter_manager::AdapterManager;
use crate::core::package::{InstalledPackage, Package, failure_among};
use crate::core::privilege::PackageMode;
use crate::runtime::tokio_spawn;

use super::{AppMessage, AppState, OperationStatus, Toast, ToastLevel, state::SEARCH_DEBOUNCE};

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

/// The tests ported from the original app root, with the exact assertions and
/// strings of section 6.4.
#[cfg(test)]
mod tests {
    use super::readable;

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
}
