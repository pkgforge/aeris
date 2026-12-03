//! The questions the interface asks before it changes the machine, and the
//! description of a repository a manager reports.

use crate::core::{package::Package, privilege::PackageMode};

/// An action held back until the person at the keyboard confirms it.
#[derive(Debug, Clone)]
pub enum ConfirmAction {
    /// Install one package for the given scope.
    Install(Package, PackageMode),
    /// Update one package for the given scope.
    Update(Package, PackageMode),
    /// Update every package the current scope can reach.
    UpdateAll(PackageMode),
    /// Update everything one manager holds, for a manager that cannot be
    /// pointed at a single package. Carries its id and name.
    UpdateEverythingIn {
        /// The manager's identifier.
        adapter_id: String,
        /// The manager's name as a person sees it.
        adapter_name: String,
        /// Whose packages are being updated.
        mode: PackageMode,
    },
    /// Install the current selection in the Browse view.
    BatchInstall {
        /// How many packages are selected.
        count: usize,
    },
    /// Update the current selection in the Updates view.
    BatchUpdate {
        /// How many packages are selected.
        count: usize,
    },
    /// Remove a specific installed entry, disambiguated by unique_key.
    RemoveInstalled {
        /// The installed package to remove.
        pkg: Package,
        /// The key distinguishing this install from another of the same name.
        unique_key: String,
        /// Whose package is being removed.
        mode: PackageMode,
    },
    /// Remove the current selection in the Installed view.
    BatchRemoveInstalled {
        /// How many packages are selected.
        count: usize,
    },
    /// Apply the soar declarative manifest.
    ApplyManifest {
        /// Whether packages absent from the manifest should be removed.
        prune: bool,
        /// The packages a prune would take off the machine.
        remove_names: Vec<String>,
    },
    /// Remove a declared package entry from the manifest file.
    RemoveManifestEntry {
        /// The name of the declaration to remove.
        name: String,
    },
    /// Replace the manifest's packages table with the current installed set.
    ImportInstalledManifest,
}

/// Which view's in-flight flag a finished worker belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkScope {
    /// The Adapters view's registry listing.
    Registry,
    /// The Adapters view's repository listing for one manager.
    Repo(String),
    /// The Adapters view's repository sync.
    Sync,
    /// The Adapters view's profile listing for one manager.
    Profile(String),
    /// The Adapters view's active profile switch.
    SwitchProfile,
    /// The Manifest view's apply.
    ManifestApply,
}

/// What a manager knows about one of the repositories it reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RepoInfo {
    /// The repository's name.
    pub name: String,
    /// The address the repository is read from.
    pub url: String,
    /// Whether this repository is read.
    pub enabled: bool,
    /// Whether the repository supplies desktop entries.
    pub desktop_integration: bool,
    /// Whether a public key is present for this repository.
    pub has_pubkey: bool,
    /// Whether signatures are checked for this repository.
    pub signature_verification: bool,
    /// How often the repository is read again, when it says so.
    pub sync_interval: Option<String>,
}
