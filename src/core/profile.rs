//! A named group of packages a manager keeps apart from its other installs.

use serde::{Deserialize, Serialize};

/// A manager profile, such as a soar profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// The manager's identifier for the profile.
    pub id: String,
    /// The human-readable name of the profile.
    pub name: String,
    /// Whether this is the profile the manager is currently using.
    pub is_active: bool,
    /// How many packages belong to the profile.
    pub package_count: u64,
}
