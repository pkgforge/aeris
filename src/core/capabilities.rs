//! What a package manager can do, so the interface never offers an operation
//! the manager cannot carry out.

use serde::{Deserialize, Serialize};

use super::privilege::PackageMode;

/// The operations a manager supports, discovered from its manifest or by
/// asking the manager directly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capabilities {
    /// Whether packages can be searched for.
    pub can_search: bool,
    /// Whether a package can be installed.
    pub can_install: bool,
    /// Whether an installed package can be removed.
    pub can_remove: bool,
    /// Whether packages can be updated.
    pub can_update: bool,
    /// Whether an update can be pointed at one package.
    ///
    /// A manager without this updates everything it holds instead, so
    /// offering to update one package would quietly act on all the others.
    pub can_update_one: bool,
    /// Whether the manager can be told to update everything it holds in one
    /// go, rather than being handed the packages to update.
    pub can_update_all: bool,
    /// Whether installed packages can be listed.
    pub can_list: bool,
    /// Whether available updates can be listed.
    pub can_list_updates: bool,
    /// Whether the manager's repositories can be synchronised.
    pub can_sync: bool,
    /// Whether an installed package can be run.
    pub can_run: bool,
    /// Whether a repository can be added.
    pub can_add_repo: bool,
    /// Whether a repository can be removed.
    pub can_remove_repo: bool,
    /// Whether the manager's repositories can be listed.
    pub can_list_repos: bool,
    /// Whether the manager has profiles.
    pub has_profiles: bool,
    /// Whether sizes are reported for packages.
    pub has_size_info: bool,
    /// Whether detailed information is available for a package.
    pub has_package_detail: bool,
    /// Whether declarative manifest diff and apply are supported.
    pub supports_declarative: bool,
    /// Whether packages can be installed for the current user.
    pub supports_user_packages: bool,
    /// Whether packages can be installed system wide.
    pub supports_system_packages: bool,
}

impl Capabilities {
    /// Whether this manager works in the given scope at all.
    ///
    /// A manager that only installs system wide has no user packages, so
    /// asking it for them would answer with system ones under the wrong name.
    pub fn works_in(&self, mode: PackageMode) -> bool {
        match mode {
            PackageMode::User => self.supports_user_packages,
            PackageMode::System => self.supports_system_packages,
        }
    }
}
