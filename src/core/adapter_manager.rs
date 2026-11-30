//! The registry of adapters the application drives, and the fan-out of
//! operations across the managers it holds.
//!
//! An adapter stays registered even when the user turns it off. Disabled
//! managers are still listed and queried for their name and capabilities;
//! they are simply left out of the work the application starts on its own.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    adapter::{Adapter, AdapterId, AdapterInfo, ProgressSender, Result},
    package::{InstallResult, Package},
    privilege::PackageMode,
};

/// Holds the registered adapters and remembers which of them the user turned
/// off.
pub struct AdapterManager {
    /// Every adapter that has been registered, keyed by its id.
    adapters: HashMap<AdapterId, Arc<dyn Adapter>>,
    /// The ids of adapters the user has turned off.
    disabled: HashSet<String>,
}

impl AdapterManager {
    /// Creates an empty manager with no adapters registered.
    pub fn new() -> Self {
        Self {
            adapters: HashMap::new(),
            disabled: HashSet::new(),
        }
    }

    /// Registers an adapter, replacing any earlier adapter with the same id.
    pub fn register(&mut self, adapter: Arc<dyn Adapter>) {
        let id = adapter.info().id.clone();
        self.adapters.insert(id, adapter);
    }

    /// Removes the adapter with the given id and forgets its disabled state.
    pub fn unregister(&mut self, id: &str) {
        self.adapters.remove(id);
        self.disabled.remove(id);
    }

    /// Replaces the whole set of disabled adapter ids.
    pub fn set_disabled(&mut self, disabled: HashSet<String>) {
        self.disabled = disabled;
    }

    /// Turns one adapter on or off by its id.
    pub fn set_adapter_enabled(&mut self, id: &str, enabled: bool) {
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_string());
        }
    }

    /// Whether the adapter with the given id is turned on.
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.contains(id)
    }

    /// The information of every registered adapter, including disabled ones.
    pub fn list_adapters(&self) -> Vec<&AdapterInfo> {
        self.adapters.values().map(|a| a.info()).collect()
    }

    /// The information of the registered adapters that are turned on.
    ///
    /// Anything deciding how to behave on its own asks this rather than the
    /// whole list, so a manager the user turned off is never driven.
    pub fn enabled_adapters(&self) -> Vec<&AdapterInfo> {
        self.adapters
            .values()
            .map(|a| a.info())
            .filter(|info| self.is_enabled(&info.id))
            .collect()
    }

    /// The information of every registered adapter paired with its enabled
    /// state.
    pub fn list_adapters_with_status(&self) -> Vec<(AdapterInfo, bool)> {
        self.adapters
            .values()
            .map(|a| {
                let info = a.info().clone();
                let enabled = self.is_enabled(&info.id);
                (info, enabled)
            })
            .collect()
    }

    /// Whether at least one registered adapter is turned on.
    pub fn any_enabled(&self) -> bool {
        self.adapters.keys().any(|id| self.is_enabled(id))
    }

    /// The sorted names of enabled adapters that do not work in the given
    /// scope, so a view can account for what it is not showing.
    pub fn outside_mode(&self, mode: PackageMode) -> Vec<String> {
        let mut names: Vec<String> = self
            .adapters
            .values()
            .filter(|a| self.is_enabled(&a.info().id) && !a.capabilities().works_in(mode))
            .map(|a| a.info().name.clone())
            .collect();
        names.sort();
        names
    }

    /// Returns the adapter registered under the given id, if any.
    pub fn get_adapter(&self, id: &str) -> Option<Arc<dyn Adapter>> {
        self.adapters.get(id).cloned()
    }

    /// Installs packages, grouping them by the adapter that owns them.
    ///
    /// A failure in one adapter is logged and skipped; the other adapters
    /// still run and their results are returned.
    pub async fn install(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<Vec<InstallResult>> {
        let mut by_adapter: HashMap<&str, Vec<&Package>> = HashMap::new();
        for pkg in packages {
            by_adapter.entry(&pkg.adapter_id).or_default().push(pkg);
        }

        let mut results = Vec::new();
        for (adapter_id, pkgs) in by_adapter {
            if let Some(adapter) = self.adapters.get(adapter_id) {
                let owned: Vec<Package> = pkgs.into_iter().cloned().collect();
                match adapter.install(&owned, progress.clone(), mode).await {
                    Ok(r) => results.extend(r),
                    Err(e) => log::error!("Install failed for {adapter_id}: {e}"),
                }
            }
        }
        Ok(results)
    }

    /// Removes packages, grouping them by the adapter that owns them.
    ///
    /// A failure in one adapter is logged and skipped; the other adapters
    /// still run.
    pub async fn remove(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<()> {
        let mut by_adapter: HashMap<&str, Vec<&Package>> = HashMap::new();
        for pkg in packages {
            by_adapter.entry(&pkg.adapter_id).or_default().push(pkg);
        }

        for (adapter_id, pkgs) in by_adapter {
            if let Some(adapter) = self.adapters.get(adapter_id) {
                let owned: Vec<Package> = pkgs.into_iter().cloned().collect();
                if let Err(e) = adapter.remove(&owned, progress.clone(), mode).await {
                    log::error!("Remove failed for {adapter_id}: {e}");
                }
            }
        }
        Ok(())
    }

    /// Updates packages, grouping them by the adapter that owns them.
    ///
    /// A failure in one adapter is logged and skipped; the other adapters
    /// still run and their results are returned.
    pub async fn update(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<Vec<InstallResult>> {
        let mut by_adapter: HashMap<&str, Vec<&Package>> = HashMap::new();
        for pkg in packages {
            by_adapter.entry(&pkg.adapter_id).or_default().push(pkg);
        }

        let mut results = Vec::new();
        for (adapter_id, pkgs) in by_adapter {
            if let Some(adapter) = self.adapters.get(adapter_id) {
                let owned: Vec<Package> = pkgs.into_iter().cloned().collect();
                match adapter.update(&owned, progress.clone(), mode).await {
                    Ok(r) => results.extend(r),
                    Err(e) => log::error!("Update failed for {adapter_id}: {e}"),
                }
            }
        }
        Ok(results)
    }

    /// Synchronises every enabled adapter that declares `can_sync`.
    ///
    /// Each adapter's result is kept under its id, including failures, so the
    /// caller can report them individually.
    pub async fn sync_all(
        &self,
        progress: Option<ProgressSender>,
    ) -> HashMap<AdapterId, Result<()>> {
        let mut results = HashMap::new();
        for (id, adapter) in &self.adapters {
            if self.is_enabled(&adapter.info().id) && adapter.capabilities().can_sync {
                results.insert(id.clone(), adapter.sync(progress.clone()).await);
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    //! Checks registration, disabled filtering, fan-out grouping and scoped
    //! synchronisation against a minimal in-memory adapter.

    use std::future::Future;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::core::{
        adapter::{AdapterError, HealthStatus},
        capabilities::Capabilities,
        config::{AdapterConfig, ConfigSchema},
        package::{InstalledPackage, PackageDetail, Update},
        profile::Profile,
        repository::Repository,
    };
    use crate::views::manifest::{ManifestApplyReport, ManifestDiff};

    /// Records the package names handed to each mock adapter.
    type CallLog = Arc<Mutex<Vec<(String, Vec<String>)>>>;

    /// Runs one asynchronous check on a fresh current-thread runtime.
    fn run<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime builds")
            .block_on(future)
    }

    /// An adapter that records its calls and returns canned results.
    struct MockAdapter {
        /// The identity reported to the manager.
        info: AdapterInfo,
        /// The capabilities reported to the manager.
        capabilities: Capabilities,
        /// Install, remove and update calls made on this adapter.
        calls: CallLog,
        /// Successful install and update results to hand back.
        results: Vec<InstallResult>,
        /// Whether install, remove and update should fail.
        fail: bool,
        /// Whether sync should fail.
        sync_fail: bool,
        /// How many times sync was called.
        sync_count: Arc<AtomicUsize>,
    }

    /// Builds an adapter's identity with the given id and name.
    fn info(id: &str, name: &str) -> AdapterInfo {
        AdapterInfo {
            id: id.into(),
            name: name.into(),
            version: "1.0".into(),
            manifest_version: "1".into(),
            capabilities: Capabilities::default(),
            enabled: true,
            is_builtin: false,
            plugin_path: None,
            description: String::new(),
            icon: None,
        }
    }

    /// Builds a package owned by the given adapter.
    fn package(adapter_id: &str, name: &str) -> Package {
        Package {
            id: name.into(),
            name: name.into(),
            version: "1.0".into(),
            adapter_id: adapter_id.into(),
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

    /// Builds a successful install result for the given package.
    fn result(name: &str) -> InstallResult {
        InstallResult {
            package_name: name.into(),
            package_id: name.into(),
            version: "1.0".into(),
            success: true,
            error: None,
        }
    }

    /// Builds a mock adapter that records calls into the shared log.
    fn mock(
        info: AdapterInfo,
        capabilities: Capabilities,
        calls: CallLog,
        results: Vec<InstallResult>,
        fail: bool,
        sync_fail: bool,
        sync_count: Arc<AtomicUsize>,
    ) -> Arc<dyn Adapter> {
        Arc::new(MockAdapter {
            info,
            capabilities,
            calls,
            results,
            fail,
            sync_fail,
            sync_count,
        })
    }

    impl MockAdapter {
        /// Records one call with the packages it was handed.
        fn record(&self, kind: &str, packages: &[Package]) {
            let names: Vec<String> = packages.iter().map(|p| p.name.clone()).collect();
            self.calls
                .lock()
                .expect("call log is held")
                .push((kind.into(), names));
        }

        /// Returns the canned failure or the canned successful results.
        fn outcome(&self) -> Result<Vec<InstallResult>> {
            if self.fail {
                Err(AdapterError::Other("canned failure".into()))
            } else {
                Ok(self.results.clone())
            }
        }
    }

    #[async_trait::async_trait]
    impl Adapter for MockAdapter {
        fn info(&self) -> &AdapterInfo {
            &self.info
        }

        fn capabilities(&self) -> &Capabilities {
            &self.capabilities
        }

        async fn search(
            &self,
            _query: &str,
            _limit: Option<usize>,
            _mode: PackageMode,
        ) -> Result<Vec<Package>> {
            Ok(Vec::new())
        }

        async fn package_detail(&self, _package_id: &str) -> Result<PackageDetail> {
            Err(AdapterError::NotSupported)
        }

        async fn install(
            &self,
            packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<Vec<InstallResult>> {
            self.record("install", packages);
            self.outcome()
        }

        async fn remove(
            &self,
            packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<()> {
            self.record("remove", packages);
            if self.fail {
                Err(AdapterError::Other("canned failure".into()))
            } else {
                Ok(())
            }
        }

        async fn update(
            &self,
            packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<Vec<InstallResult>> {
            self.record("update", packages);
            self.outcome()
        }

        async fn update_all(
            &self,
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn list_installed(&self, _mode: PackageMode) -> Result<Vec<InstalledPackage>> {
            Ok(Vec::new())
        }

        async fn list_updates(&self, _mode: PackageMode) -> Result<Vec<Update>> {
            Ok(Vec::new())
        }

        async fn sync(&self, _progress: Option<ProgressSender>) -> Result<()> {
            self.sync_count.fetch_add(1, Ordering::SeqCst);
            if self.sync_fail {
                Err(AdapterError::Other("canned sync failure".into()))
            } else {
                Ok(())
            }
        }

        async fn list_profiles(&self) -> Result<Vec<Profile>> {
            Err(AdapterError::NotSupported)
        }

        async fn active_profile(&self) -> Result<Profile> {
            Err(AdapterError::NotSupported)
        }

        async fn switch_profile(&self, _profile_id: &str) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn list_repositories(&self) -> Result<Vec<Repository>> {
            Err(AdapterError::NotSupported)
        }

        async fn add_repository(&self, _repo: &Repository) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn remove_repository(&self, _repo_name: &str) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn set_repo_enabled(
            &self,
            _name: &str,
            _enabled: bool,
            _mode: PackageMode,
        ) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        fn config_schema(&self) -> Option<ConfigSchema> {
            None
        }

        fn initial_config(&self) -> Option<AdapterConfig> {
            None
        }

        async fn get_config(&self) -> Result<AdapterConfig> {
            Err(AdapterError::NotSupported)
        }

        async fn set_config(&self, _config: &AdapterConfig) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn set_config_for_mode(
            &self,
            _config: &AdapterConfig,
            _mode: PackageMode,
        ) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn run_package(&self, _package: &Package, _args: &[String]) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn health_check(&self) -> Result<HealthStatus> {
            Ok(HealthStatus::default())
        }

        async fn paths(&self) -> Result<HashMap<String, String>> {
            Err(AdapterError::NotSupported)
        }

        async fn declarative_diff(&self) -> Result<ManifestDiff> {
            Err(AdapterError::NotSupported)
        }

        async fn declarative_apply(
            &self,
            _prune: bool,
            _progress: Option<ProgressSender>,
        ) -> Result<ManifestApplyReport> {
            Err(AdapterError::NotSupported)
        }
    }

    /// Registering the same id twice keeps only the second adapter.
    #[test]
    fn register_overwrites_the_adapter_with_the_same_id() {
        let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
        let sync_a = Arc::new(AtomicUsize::new(0));
        let sync_b = Arc::new(AtomicUsize::new(0));
        let mut manager = AdapterManager::new();
        manager.register(mock(
            info("soar", "First"),
            Capabilities::default(),
            calls.clone(),
            vec![result("first")],
            false,
            false,
            sync_a,
        ));
        manager.register(mock(
            info("soar", "Second"),
            Capabilities::default(),
            calls,
            vec![result("second")],
            false,
            false,
            sync_b,
        ));

        assert_eq!(manager.list_adapters().len(), 1);
        assert_eq!(manager.list_adapters()[0].name, "Second");
        assert_eq!(
            manager
                .get_adapter("soar")
                .expect("adapter is registered")
                .info()
                .name,
            "Second"
        );
    }

    /// Disabling an adapter filters the enabled list and status view but not
    /// the full list.
    #[test]
    fn disabling_filters_enabled_adapters_but_not_the_full_list() {
        let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
        let sync_count = Arc::new(AtomicUsize::new(0));
        let mut manager = AdapterManager::new();
        manager.register(mock(
            info("soar", "Soar"),
            Capabilities::default(),
            calls.clone(),
            Vec::new(),
            false,
            false,
            sync_count.clone(),
        ));
        manager.register(mock(
            info("pacstall", "Pacstall"),
            Capabilities::default(),
            calls,
            Vec::new(),
            false,
            false,
            sync_count,
        ));

        assert!(manager.any_enabled());
        manager.set_adapter_enabled("soar", false);

        assert_eq!(manager.list_adapters().len(), 2);
        assert_eq!(manager.enabled_adapters().len(), 1);
        assert_eq!(manager.enabled_adapters()[0].id, "pacstall");
        assert!(!manager.is_enabled("soar"));

        let statuses = manager.list_adapters_with_status();
        assert_eq!(statuses.len(), 2);
        assert_eq!(statuses.iter().filter(|(_, on)| *on).count(), 1);
        assert_eq!(
            statuses
                .iter()
                .find(|(item, _)| item.id == "soar")
                .map(|(_, on)| *on),
            Some(false)
        );

        manager.unregister("soar");
        manager.set_disabled(HashSet::from(["pacstall".to_string()]));
        assert!(!manager.any_enabled());
        assert!(manager.enabled_adapters().is_empty());

        manager.set_adapter_enabled("pacstall", true);
        assert!(manager.is_enabled("pacstall"));
        assert_eq!(manager.enabled_adapters()[0].id, "pacstall");
    }

    /// Unregistering an adapter also forgets its disabled state, and adapters
    /// outside the requested scope are named in sorted order.
    #[test]
    fn unregister_and_outside_mode_report_the_enabled_scope() {
        let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
        let sync_count = Arc::new(AtomicUsize::new(0));
        let mut soar = Capabilities::default();
        soar.supports_user_packages = true;
        let mut apt = Capabilities::default();
        apt.supports_system_packages = true;
        let mut manager = AdapterManager::new();
        manager.register(mock(
            info("zypp", "Zypp"),
            Capabilities::default(),
            calls.clone(),
            Vec::new(),
            false,
            false,
            sync_count.clone(),
        ));
        manager.register(mock(
            info("apt", "Apt"),
            apt,
            calls.clone(),
            Vec::new(),
            false,
            false,
            sync_count.clone(),
        ));
        manager.register(mock(
            info("soar", "Soar"),
            soar,
            calls,
            Vec::new(),
            false,
            false,
            sync_count,
        ));

        assert_eq!(
            manager.outside_mode(PackageMode::User),
            vec!["Apt".to_string(), "Zypp".to_string()]
        );
        manager.set_adapter_enabled("zypp", false);
        assert_eq!(
            manager.outside_mode(PackageMode::User),
            vec!["Apt".to_string()]
        );

        manager.unregister("soar");
        assert!(manager.get_adapter("soar").is_none());
    }

    /// Install fans out to each adapter with only that adapter's packages and
    /// returns the successful results even when another adapter fails.
    #[test]
    fn install_fan_out_groups_packages_per_adapter() {
        run(async {
            let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
            let sync_count = Arc::new(AtomicUsize::new(0));
            let mut manager = AdapterManager::new();
            manager.register(mock(
                info("soar", "Soar"),
                Capabilities::default(),
                calls.clone(),
                vec![result("neofetch")],
                false,
                false,
                sync_count.clone(),
            ));
            manager.register(mock(
                info("pacstall", "Pacstall"),
                Capabilities::default(),
                calls.clone(),
                vec![result("jq")],
                false,
                false,
                sync_count,
            ));

            let packages = vec![
                package("soar", "neofetch"),
                package("pacstall", "jq"),
                package("soar", "bat"),
                package("unknown", "fd"),
            ];

            let installed = manager
                .install(&packages, None, PackageMode::User)
                .await
                .expect("fan-out itself succeeds");
            assert_eq!(installed.len(), 2);

            let logged = calls.lock().expect("call log is held").clone();
            assert_eq!(logged.len(), 2);
            let soar: Vec<&Vec<String>> = logged
                .iter()
                .filter(|(kind, names)| kind == "install" && names.iter().any(|n| n == "neofetch"))
                .map(|(_, names)| names)
                .collect();
            assert_eq!(soar, vec![&vec!["neofetch".to_string(), "bat".to_string()]]);
            assert!(
                logged
                    .iter()
                    .any(|(kind, names)| kind == "install" && names == &vec!["jq".to_string()])
            );
            assert!(
                !logged
                    .iter()
                    .any(|(kind, names)| kind == "install" && names.iter().any(|n| n == "fd"))
            );
        });
    }

    /// A failure in one adapter is logged and swallowed; the other adapter's
    /// successful results still come back.
    #[test]
    fn fan_out_logs_and_swallows_an_adapter_failure() {
        run(async {
            let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
            let sync_count = Arc::new(AtomicUsize::new(0));
            let mut manager = AdapterManager::new();
            manager.register(mock(
                info("soar", "Soar"),
                Capabilities::default(),
                calls.clone(),
                vec![result("neofetch")],
                false,
                false,
                sync_count.clone(),
            ));
            manager.register(mock(
                info("pacstall", "Pacstall"),
                Capabilities::default(),
                calls.clone(),
                Vec::new(),
                true,
                false,
                sync_count,
            ));

            let packages = vec![package("soar", "neofetch"), package("pacstall", "jq")];
            let installed = manager
                .install(&packages, None, PackageMode::User)
                .await
                .expect("fan-out itself succeeds");
            assert_eq!(installed.len(), 1);
            assert_eq!(installed[0].package_name, "neofetch");

            manager
                .remove(&packages, None, PackageMode::User)
                .await
                .expect("fan-out itself succeeds");
            let updated = manager
                .update(&packages, None, PackageMode::User)
                .await
                .expect("fan-out itself succeeds");
            assert_eq!(updated.len(), 1);

            let logged = calls.lock().expect("call log is held").clone();
            assert_eq!(logged.len(), 6);
        });
    }

    /// Sync runs only for enabled adapters that declare the capability, and
    /// keeps each adapter's own result.
    #[test]
    fn sync_all_only_calls_enabled_adapters_that_can_sync() {
        run(async {
            let calls: CallLog = Arc::new(Mutex::new(Vec::new()));
            let mut capable = Capabilities::default();
            capable.can_sync = true;
            let sync_a = Arc::new(AtomicUsize::new(0));
            let sync_b = Arc::new(AtomicUsize::new(0));
            let sync_c = Arc::new(AtomicUsize::new(0));
            let mut manager = AdapterManager::new();
            manager.register(mock(
                info("soar", "Soar"),
                capable,
                calls.clone(),
                Vec::new(),
                false,
                false,
                sync_a.clone(),
            ));
            manager.register(mock(
                info("pacstall", "Pacstall"),
                capable,
                calls.clone(),
                Vec::new(),
                false,
                true,
                sync_b.clone(),
            ));
            manager.register(mock(
                info("apt", "Apt"),
                Capabilities::default(),
                calls,
                Vec::new(),
                false,
                false,
                sync_c.clone(),
            ));
            manager.set_adapter_enabled("pacstall", false);

            let results = manager.sync_all(None).await;
            assert_eq!(results.len(), 1);
            assert!(results.contains_key("soar"));
            assert!(results["soar"].is_ok());
            assert_eq!(sync_a.load(Ordering::SeqCst), 1);
            assert_eq!(sync_b.load(Ordering::SeqCst), 0);
            assert_eq!(sync_c.load(Ordering::SeqCst), 0);

            manager.set_adapter_enabled("pacstall", true);
            let results = manager.sync_all(None).await;
            assert_eq!(results.len(), 2);
            assert!(results["pacstall"].is_err());
            assert_eq!(sync_b.load(Ordering::SeqCst), 1);
        });
    }
}
