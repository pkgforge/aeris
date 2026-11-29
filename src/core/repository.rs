//! A source a manager reads packages from.

use serde::{Deserialize, Serialize};

/// A repository configured in a package manager.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Repository {
    /// The human-readable name of the repository.
    pub name: String,
    /// The address the repository is read from.
    pub url: String,
    /// Whether the repository is enabled.
    pub enabled: bool,
    /// A description of the repository, when the manager gives one.
    pub description: Option<String>,
}
