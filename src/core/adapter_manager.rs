//! The registry of adapters the application drives.
//!
//! An adapter stays registered even when the user turns it off. Disabled
//! managers are still listed and queried for their name and capabilities;
//! they are simply left out of the work the application starts on its own.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    adapter::{Adapter, AdapterId, AdapterInfo},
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
}

#[cfg(test)]
mod tests {
    //! Checks registration, disabled filtering and scope reporting against a
    //! minimal in-memory adapter.

    use super::*;
    use crate::core::{
        adapter::{AdapterError, ProgressSender, Result},
        capabilities::Capabilities,
        config::{AdapterConfig, ConfigSchema},
        package::{InstallResult, Package},
        package::{InstalledPackage, PackageDetail, Update},
        profile::Profile,
        repository::Repository,
    };
    use crate::views::manifest::{ManifestApplyReport, ManifestDiff};

    /// An adapter that reports an identity and capabilities and does nothing.
    struct MockAdapter {
        /// The identity reported to the manager.
        info: AdapterInfo,
        /// The capabilities reported to the manager.
        capabilities: Capabilities,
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

    /// Builds a mock adapter with the given identity and capabilities.
    fn mock(info: AdapterInfo, capabilities: Capabilities) -> Arc<dyn Adapter> {
        Arc::new(MockAdapter { info, capabilities })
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
            _packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<Vec<InstallResult>> {
            Ok(Vec::new())
        }

        async fn remove(
            &self,
            _packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<()> {
            Ok(())
        }

        async fn update(
            &self,
            _packages: &[Package],
            _progress: Option<ProgressSender>,
            _mode: PackageMode,
        ) -> Result<Vec<InstallResult>> {
            Ok(Vec::new())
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
            Ok(())
        }

        async fn list_profiles(&self) -> Result<Vec<Profile>> {
            Err(AdapterError::NotSupported)
        }

        async fn switch_profile(&self, _profile_id: &str) -> Result<()> {
            Err(AdapterError::NotSupported)
        }

        async fn list_repositories(&self) -> Result<Vec<Repository>> {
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
        let mut manager = AdapterManager::new();
        manager.register(mock(info("soar", "First"), Capabilities::default()));
        manager.register(mock(info("soar", "Second"), Capabilities::default()));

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
        let mut manager = AdapterManager::new();
        manager.register(mock(info("soar", "Soar"), Capabilities::default()));
        manager.register(mock(info("pacstall", "Pacstall"), Capabilities::default()));

        assert_eq!(manager.enabled_adapters().len(), 2);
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
        assert!(manager.enabled_adapters().is_empty());

        manager.set_adapter_enabled("pacstall", true);
        assert!(manager.is_enabled("pacstall"));
        assert_eq!(manager.enabled_adapters()[0].id, "pacstall");
    }

    /// Unregistering an adapter also forgets its disabled state, and adapters
    /// outside the requested scope are named in sorted order.
    #[test]
    fn unregister_and_outside_mode_report_the_enabled_scope() {
        let soar = Capabilities {
            supports_user_packages: true,
            ..Capabilities::default()
        };
        let apt = Capabilities {
            supports_system_packages: true,
            ..Capabilities::default()
        };
        let mut manager = AdapterManager::new();
        manager.register(mock(info("zypp", "Zypp"), Capabilities::default()));
        manager.register(mock(info("apt", "Apt"), apt));
        manager.register(mock(info("soar", "Soar"), soar));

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
}
