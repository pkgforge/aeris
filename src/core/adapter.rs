//! The contract every package manager adapter implements, and the events and
//! results that travel across it.

use std::{collections::HashMap, path::PathBuf};

use crate::views::manifest::{ManifestApplyReport, ManifestDiff};

use super::{
    capabilities, config::*, package::*, privilege::PackageMode, profile::Profile,
    repository::Repository,
};

/// The identifier of the manager that owns a package or an operation.
pub type AdapterId = String;
/// The channel an operation writes its progress to, if the caller wants it.
pub type ProgressSender = tokio::sync::mpsc::UnboundedSender<ProgressEvent>;

/// Something an adapter reports while an operation is running.
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    /// Bytes downloaded so far for one package.
    Download {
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
    Phase {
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
    /// [`ProgressEvent::Phase`] carries the shortened form shown on a card.
    Status {
        /// The manager that wrote the line.
        adapter_id: AdapterId,
        /// The package the line is about.
        package_id: String,
        /// The line exactly as the manager wrote it.
        message: String,
    },
    /// The manager stopped to ask something and is waiting on the answer.
    ///
    /// Whatever is sent back is written to it as though typed. Dropping the
    /// sender says nobody will answer, and the manager is given up on.
    Asked {
        /// The manager asking the question.
        adapter_id: AdapterId,
        /// The package the question is about.
        package_id: String,
        /// The question to put to the user.
        question: String,
        /// Where the user's answer is sent.
        answer: std::sync::mpsc::Sender<String>,
    },
    /// The operation for one package finished successfully.
    Completed {
        /// The manager that finished.
        adapter_id: AdapterId,
        /// The package that finished.
        package_id: String,
    },
    /// The operation for one package failed.
    Failed {
        /// The manager that failed.
        adapter_id: AdapterId,
        /// The package that failed.
        package_id: String,
        /// What the manager said about the failure.
        error: String,
    },
    /// Progress across all the packages of one batch.
    BatchProgress {
        /// The manager running the batch.
        adapter_id: AdapterId,
        /// How many packages are done.
        completed: u32,
        /// How many packages the batch holds.
        total: u32,
        /// How many of the completed packages failed.
        failed: u32,
    },
}

/// Tells one manager's package from another's of the same name.
///
/// Package ids are only unique within the manager that named them, so two
/// managers offering `neofetch` would otherwise be the same package as far
/// as anything keyed by id is concerned.
pub fn package_key(adapter_id: &str, package_id: &str) -> String {
    format!("{adapter_id}:{package_id}")
}

/// Composite key for tracking per-package progress.
pub fn progress_key(adapter_id: &str, package_id: &str) -> String {
    package_key(adapter_id, package_id)
}

/// Where work that names no package reports, such as a manager updating
/// everything it holds.
pub fn manager_progress_key(adapter_id: &str) -> String {
    progress_key(adapter_id, "")
}

/// Why an adapter could not carry out an operation.
#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    /// No adapter with the requested id is registered.
    #[error("Adapter not found: {0}")]
    NotFound(String),
    /// The adapter has no package with the requested id.
    #[error("Package not found: {0}")]
    PackageNotFound(String),
    /// The manager refused for lack of rights; its own words are kept.
    #[error("{0}")]
    PermissionDenied(String),
    /// A request to a remote source failed.
    #[error("Network error: {0}")]
    NetworkError(String),
    /// The manager's output could not be read in the expected form.
    #[error("Parse error: {0}")]
    ParseError(String),
    /// The adapter does not implement this operation.
    #[error("Operation not supported")]
    NotSupported,
    /// The plugin itself reported a failure.
    #[error("Plugin error: {0}")]
    PluginError(String),
    /// Reading or writing a file failed.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    /// An error that belongs to none of the categories above.
    #[error("{0}")]
    Other(String),
}

/// The result of an adapter operation.
pub type Result<T> = std::result::Result<T, AdapterError>;

/// What an adapter says about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct AdapterInfo {
    /// The manager's unique identifier.
    pub id: AdapterId,
    /// The human-readable name of the manager.
    pub name: String,
    /// The version of the manager being driven.
    pub version: String,
    /// The version of the manifest describing it, which is what the registry
    /// offers updates to. A manager keeps its own version, and the two move
    /// apart the moment either is updated without the other.
    pub manifest_version: String,
    /// The operations this manager supports.
    pub capabilities: capabilities::Capabilities,
    /// Whether the user has disabled this adapter.
    pub enabled: bool,
    /// Whether the adapter ships with Aeris rather than coming from a plugin.
    pub is_builtin: bool,
    /// Where the plugin manifest was loaded from, for plugin adapters.
    pub plugin_path: Option<PathBuf>,
    /// A short description of the manager.
    pub description: String,
    /// An icon name or path for the manager, when it has one.
    pub icon: Option<String>,
}

/// The outcome of asking an adapter whether it is working.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct HealthStatus {
    /// Whether the manager answered and its state looks sound.
    pub healthy: bool,
    /// What the manager said about its state.
    pub message: String,
    /// How many packages it holds, when it reports that.
    pub package_count: Option<u64>,
    /// How many repositories it holds, when it reports that.
    pub repo_count: Option<u32>,
    /// How much space its cache takes, when it reports that.
    pub cache_size: Option<u64>,
}

/// The operations a package manager adapter can be asked to perform.
#[async_trait::async_trait]
pub trait Adapter: Send + Sync {
    /// The adapter's identity and descriptive information.
    fn info(&self) -> &AdapterInfo;

    /// The operations the underlying manager supports.
    fn capabilities(&self) -> &capabilities::Capabilities;

    /// Find packages matching a query, up to an optional limit.
    async fn search(
        &self,
        query: &str,
        limit: Option<usize>,
        mode: PackageMode,
    ) -> Result<Vec<Package>>;

    /// Look up everything the manager knows about one package.
    async fn package_detail(&self, _package_id: &str) -> Result<PackageDetail> {
        Err(AdapterError::NotSupported)
    }

    /// Install the given packages and report each outcome.
    async fn install(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<Vec<InstallResult>>;

    /// Remove the given packages.
    async fn remove(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<()>;

    /// Update the given packages and report each outcome.
    async fn update(
        &self,
        packages: &[Package],
        progress: Option<ProgressSender>,
        mode: PackageMode,
    ) -> Result<Vec<InstallResult>>;

    /// Update everything the manager holds, without naming any of it.
    ///
    /// The only way to update at all for a manager that cannot be pointed at
    /// one package, and the cheaper way for one that can.
    async fn update_all(
        &self,
        _progress: Option<ProgressSender>,
        _mode: PackageMode,
    ) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// List the packages installed in the given scope.
    async fn list_installed(&self, mode: PackageMode) -> Result<Vec<InstalledPackage>>;

    /// List the updates available in the given scope.
    async fn list_updates(&self, mode: PackageMode) -> Result<Vec<Update>>;

    /// Refresh the manager's package metadata.
    async fn sync(&self, _progress: Option<ProgressSender>) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// List the profiles the manager keeps packages in.
    async fn list_profiles(&self) -> Result<Vec<Profile>> {
        Err(AdapterError::NotSupported)
    }

    /// The profile the manager is currently using.
    async fn active_profile(&self) -> Result<Profile> {
        Err(AdapterError::NotSupported)
    }

    /// Change the manager's active profile.
    async fn switch_profile(&self, _profile_id: &str) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// List the repositories the manager reads packages from.
    async fn list_repositories(&self) -> Result<Vec<Repository>> {
        Err(AdapterError::NotSupported)
    }

    /// Add a repository to the manager.
    async fn add_repository(&self, _repo: &Repository) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// Remove a repository by name.
    async fn remove_repository(&self, _repo_name: &str) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// Enable or disable a repository in the given scope.
    async fn set_repo_enabled(
        &self,
        _name: &str,
        _enabled: bool,
        _mode: PackageMode,
    ) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// The settings the manager lets a user edit, when it describes them.
    fn config_schema(&self) -> Option<ConfigSchema> {
        None
    }

    /// The settings to write when the manager has no stored configuration.
    fn initial_config(&self) -> Option<AdapterConfig> {
        None
    }

    /// The settings currently stored for the manager.
    async fn get_config(&self) -> Result<AdapterConfig> {
        Err(AdapterError::NotSupported)
    }

    /// Replace the settings stored for the manager.
    async fn set_config(&self, _config: &AdapterConfig) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// Replace the settings for one scope, falling back to the general write.
    async fn set_config_for_mode(&self, config: &AdapterConfig, _mode: PackageMode) -> Result<()> {
        self.set_config(config).await
    }

    /// Run an installed package with the given arguments.
    async fn run_package(&self, _package: &Package, _args: &[String]) -> Result<()> {
        Err(AdapterError::NotSupported)
    }

    /// Ask the manager whether it is working and what it holds.
    async fn health_check(&self) -> Result<HealthStatus> {
        Ok(HealthStatus::default())
    }

    /// Where this manager keeps the files a frontend may read or edit, keyed
    /// by what each one is. A file soar owns is soar's to define, so this
    /// reports the locations rather than trying to describe the contents.
    async fn paths(&self) -> Result<HashMap<String, String>> {
        Err(AdapterError::NotSupported)
    }

    /// What applying the declarative configuration would change.
    ///
    /// Packages installed but not declared are always reported, so the view
    /// can show them; whether they are removed is decided when applying.
    async fn declarative_diff(&self) -> Result<ManifestDiff> {
        Err(AdapterError::NotSupported)
    }

    /// Apply the declarative configuration, removing undeclared packages only
    /// when asked to prune.
    async fn declarative_apply(
        &self,
        _prune: bool,
        _progress: Option<ProgressSender>,
    ) -> Result<ManifestApplyReport> {
        Err(AdapterError::NotSupported)
    }
}

#[cfg(test)]
mod tests {
    //! Checks the keys, error text and trait surface other modules rely on.

    mod keys {
        //! The three key shapes are shared by selection and progress tracking.

        use crate::core::adapter::{manager_progress_key, package_key, progress_key};

        /// Progress keys and package keys name the same thing the same way.
        #[test]
        fn package_and_progress_keys_share_one_shape() {
            assert_eq!(package_key("soar", "neofetch"), "soar:neofetch");
            assert_eq!(progress_key("soar", "neofetch"), "soar:neofetch");
            assert_eq!(package_key("pacstall", "jq"), "pacstall:jq");
            assert_eq!(progress_key("pacstall", "jq"), "pacstall:jq");
            assert_eq!(package_key("", ""), ":");
        }

        /// Manager-wide work reports under the adapter id and an empty id.
        #[test]
        fn the_manager_key_uses_an_empty_package_id() {
            assert_eq!(manager_progress_key("soar"), "soar:");
            assert_eq!(manager_progress_key("pacstall"), "pacstall:");
            assert_eq!(manager_progress_key(""), ":");
            assert_eq!(manager_progress_key("soar"), progress_key("soar", ""));
        }
    }

    mod errors {
        //! Error text is part of the contract shown to the user.

        use crate::core::adapter::AdapterError;

        /// Every variant renders its exact message.
        #[test]
        fn every_adapter_error_has_its_exact_display_text() {
            assert_eq!(
                AdapterError::NotFound("soar".into()).to_string(),
                "Adapter not found: soar"
            );
            assert_eq!(
                AdapterError::PackageNotFound("neofetch".into()).to_string(),
                "Package not found: neofetch"
            );
            assert_eq!(
                AdapterError::PermissionDenied("not allowed".into()).to_string(),
                "not allowed"
            );
            assert_eq!(
                AdapterError::NetworkError("offline".into()).to_string(),
                "Network error: offline"
            );
            assert_eq!(
                AdapterError::ParseError("bad line".into()).to_string(),
                "Parse error: bad line"
            );
            assert_eq!(
                AdapterError::NotSupported.to_string(),
                "Operation not supported"
            );
            assert_eq!(
                AdapterError::PluginError("bad plugin".into()).to_string(),
                "Plugin error: bad plugin"
            );
            assert_eq!(
                AdapterError::Io(std::io::Error::other("gone")).to_string(),
                "IO error: gone"
            );
            assert_eq!(
                AdapterError::Other("something else".into()).to_string(),
                "something else"
            );
        }

        /// An IO error is converted into the adapter error that wraps it.
        #[test]
        fn an_io_error_converts_into_the_io_variant() {
            let error: AdapterError = std::io::Error::other("gone").into();
            assert_eq!(error.to_string(), "IO error: gone");
        }
    }

    mod surface {
        //! The trait's declared method set is pinned against drift.

        /// The 28 methods in the order the trait declares them.
        const METHODS: [&str; 28] = [
            "info",
            "capabilities",
            "search",
            "package_detail",
            "install",
            "remove",
            "update",
            "update_all",
            "list_installed",
            "list_updates",
            "sync",
            "list_profiles",
            "active_profile",
            "switch_profile",
            "list_repositories",
            "add_repository",
            "remove_repository",
            "set_repo_enabled",
            "config_schema",
            "initial_config",
            "get_config",
            "set_config",
            "set_config_for_mode",
            "run_package",
            "health_check",
            "paths",
            "declarative_diff",
            "declarative_apply",
        ];

        /// Every named method is declared once on the trait.
        #[test]
        fn the_trait_declares_all_twenty_eight_methods() {
            let source = include_str!("adapter.rs");
            for name in METHODS {
                let sync = format!("\n    fn {name}(");
                let asynchronous = format!("\n    async fn {name}(");
                assert!(
                    source.contains(&sync) || source.contains(&asynchronous),
                    "{name} is missing from the trait"
                );
            }
        }

        /// No extra trait method slipped past the named list.
        #[test]
        fn the_trait_has_no_more_than_twenty_eight_methods() {
            let source = include_str!("adapter.rs");
            let declared = source
                .lines()
                .filter(|line| line.starts_with("    fn ") || line.starts_with("    async fn "))
                .count();
            assert_eq!(declared, METHODS.len());
        }
    }
}
