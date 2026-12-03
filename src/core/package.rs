//! The package records adapters report and the install results they return.

use serde::{Deserialize, Serialize};

use super::adapter::{AdapterId, package_key};

/// The identifier a manager gives a package.
pub type PackageId = String;

/// A package as it appears in a search, a listing or a detail view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    /// The manager's identifier for the package.
    pub id: PackageId,
    /// The human-readable name of the package.
    pub name: String,
    /// The version of the package.
    pub version: String,
    /// The identifier of the manager that owns the package.
    pub adapter_id: AdapterId,
    /// A short description of the package, when the manager gives one.
    pub description: Option<String>,
    /// The download size in bytes, when known.
    pub size: Option<u64>,
    /// The package's home page, when known.
    pub homepage: Option<String>,
    /// The package's licence, when known.
    pub license: Option<String>,
    /// Whether the package is installed.
    pub installed: bool,
    /// Whether a newer version is available.
    pub update_available: bool,
    /// The package's category, when the manager gives one.
    pub category: Option<String>,
    /// The tags attached to the package.
    pub tags: Vec<String>,
    /// A URL for the package's icon, when known.
    pub icon_url: Option<String>,
}

/// What a manager knows about one package beyond what a listing carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageDetail {
    /// The package this detail is about.
    pub package: Package,
    /// What the package is built as, in the manager's own words.
    pub pkg_type: Option<String>,
    /// Where the package is built from.
    pub source: Option<String>,
    /// The date the package was built, when reported.
    pub build_date: Option<String>,
    /// The URL the package is downloaded from, when reported.
    pub download_url: Option<String>,
    /// Whatever else the manager reports, labelled as it asked. Aeris shows
    /// these without knowing what any of them mean.
    #[serde(default)]
    pub extra: Vec<(String, String)>,
}

/// A package that is installed on this machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstalledPackage {
    /// The installed package.
    pub package: Package,
    /// When the package was installed, in the manager's own words.
    pub installed_at: String,
    /// The size the package takes on disk.
    pub install_size: u64,
    /// The path the package was installed to, when known.
    pub install_path: Option<String>,
    /// Whether the package is pinned to its version.
    pub pinned: bool,
    /// Whether the package was installed as a dependency.
    pub auto_installed: bool,
    /// Whether the installation is healthy.
    pub is_healthy: bool,
    /// The profile the package belongs to, when the manager has profiles.
    pub profile: Option<String>,
}

impl InstalledPackage {
    /// Unique key for selection/tracking, distinguishing different installs of the same package.
    pub fn unique_key(&self) -> String {
        format!(
            "{}@{}",
            package_key(&self.package.adapter_id, &self.package.id),
            self.package.version
        )
    }
}

/// An update available for an installed package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    /// The package that can be updated.
    pub package: Package,
    /// The version currently installed.
    pub current_version: String,
    /// The version the update would install.
    pub new_version: String,
    /// The size of the download, when known.
    pub download_size: Option<u64>,
    /// Whether the update is a security update.
    pub is_security: bool,
    /// A URL for the update's changelog, when known.
    pub changelog_url: Option<String>,
}

/// The outcome of installing one package.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallResult {
    /// The name of the package.
    pub package_name: String,
    /// The identifier of the package.
    pub package_id: String,
    /// The version that was attempted.
    pub version: String,
    /// Whether the install succeeded.
    pub success: bool,
    /// The reason it failed, when one was given.
    pub error: Option<String>,
}

/// What went wrong across results that report a package at a time, or nothing
/// when every one of them went through.
///
/// An operation can answer without complaining and still have failed for each
/// package it was handed, so this is what decides whether it worked. Reading
/// the outer result alone would call a failed install a success.
pub fn failure_among(results: &[InstallResult]) -> Option<String> {
    let failed: Vec<&InstallResult> = results.iter().filter(|r| !r.success).collect();
    let first = failed.first()?;
    let reason = first
        .error
        .clone()
        .unwrap_or_else(|| "it gave no reason".to_string());

    Some(if failed.len() == 1 {
        reason
    } else {
        format!(
            "{} of {} failed. {}: {reason}",
            failed.len(),
            results.len(),
            first.package_name
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{InstallResult, InstalledPackage, Package, failure_among};

    /// A package record with the given adapter, id and version.
    fn installed(adapter: &str, id: &str, version: &str) -> InstalledPackage {
        InstalledPackage {
            package: Package {
                id: id.to_string(),
                name: id.to_string(),
                version: version.to_string(),
                adapter_id: adapter.to_string(),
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
            install_size: 10,
            install_path: None,
            pinned: false,
            auto_installed: false,
            is_healthy: true,
            profile: None,
        }
    }

    /// A unique key joins the adapter-qualified package key with the version.
    #[test]
    fn a_package_key_names_the_adapter_id_and_version() {
        assert_eq!(installed("soar", "fd", "1.0").unique_key(), "soar:fd@1.0");
        assert_eq!(
            installed("pacstall", "fd", "2.0").unique_key(),
            "pacstall:fd@2.0"
        );
        assert_ne!(
            installed("soar", "fd", "1.0").unique_key(),
            installed("soar", "fd", "1.1").unique_key()
        );
    }

    fn result(name: &str, success: bool, error: Option<&str>) -> InstallResult {
        InstallResult {
            package_name: name.to_string(),
            package_id: name.to_string(),
            version: "1.0".into(),
            success,
            error: error.map(ToString::to_string),
        }
    }

    #[test]
    fn an_operation_that_answered_can_still_have_failed() {
        assert_eq!(failure_among(&[]), None);
        assert_eq!(failure_among(&[result("fd", true, None)]), None);

        assert_eq!(
            failure_among(&[result("firefox-bin", false, Some("bwrap: not permitted"))]).as_deref(),
            Some("bwrap: not permitted")
        );

        assert_eq!(
            failure_among(&[result("fd", false, None)]).as_deref(),
            Some("it gave no reason")
        );

        assert_eq!(
            failure_among(&[
                result("fd", true, None),
                result("firefox-bin", false, Some("no")),
                result("jq", false, Some("also no")),
            ])
            .as_deref(),
            Some("2 of 3 failed. firefox-bin: no")
        );
    }
}
