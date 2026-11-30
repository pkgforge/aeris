//! The user's persisted choices, read from and written to a TOML file.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::core::registry::{self, Source};
use crate::theme::AppTheme;

/// How often the registry is read again when nothing says otherwise.
const DEFAULT_REGISTRY_SYNC: Duration = Duration::from_secs(3 * 60 * 60);

/// Read a duration written the way a person would, such as `30m` or `3h`.
fn parse_interval(written: &str) -> Option<Duration> {
    let (count, unit) = written.split_at(written.len().checked_sub(1)?);
    let count: u64 = count.trim().parse().ok()?;

    let seconds = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return None,
    };

    Some(Duration::from_secs(count * seconds))
}

/// The destinations the interface can show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    /// The overview of what is installed and what can be updated.
    #[default]
    Dashboard,
    /// The list of adapters available from the registries.
    Browse,
    /// The adapters installed on this machine.
    Installed,
    /// The adapters that have updates available.
    Updates,
    /// The detail page for one adapter.
    AdapterInfo,
    /// The manifest of one adapter.
    Manifest,
    /// The preferences page.
    Settings,
}

impl View {
    /// The destinations that may be chosen as the startup view.
    pub const ALL: [View; 4] = [
        View::Dashboard,
        View::Browse,
        View::Installed,
        View::Updates,
    ];
}

/// The choices the user has saved on disk.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AerisConfig {
    /// The saved theme name.
    pub theme: Option<String>,
    /// The saved startup view name.
    pub startup_view: Option<String>,
    /// The adapter used when none is named for an operation.
    pub default_adapter: Option<String>,
    /// Whether desktop notifications are wanted.
    pub notifications: Option<bool>,
    /// A single registry address, used when no list is set.
    pub registry_url: Option<String>,
    /// Every registry to read, in the order they are trusted.
    #[serde(default)]
    pub registries: Vec<Source>,
    /// How long the copy of the registry on disk stays good for.
    pub registry_sync_interval: Option<String>,
    /// Where the map from a package name to its application is read from.
    pub icon_map_url: Option<String>,
    /// Where the index of published icons is read from.
    pub icon_index_url: Option<String>,
    /// Per-adapter settings, keyed by adapter id.
    #[serde(default)]
    pub adapters: HashMap<String, HashMap<String, String>>,
    /// The ids of adapters the user has turned off.
    #[serde(default)]
    pub disabled_adapters: Vec<String>,
}

impl AerisConfig {
    /// The file the configuration is kept in.
    pub fn config_path() -> PathBuf {
        crate::xdg::config_home().join("aeris").join("config.toml")
    }

    /// Read the configuration, falling back to defaults when it cannot be read.
    pub fn load() -> Self {
        let path = Self::config_path();
        match std::fs::read_to_string(&path) {
            Ok(contents) => toml::from_str(&contents).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Write the configuration as pretty TOML, creating its parent directory.
    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }

        let contents = toml::to_string_pretty(self).map_err(|e| e.to_string())?;

        std::fs::write(&path, contents).map_err(|e| e.to_string())
    }

    /// How long to keep the registry listing before reading it again.
    ///
    /// `None` means never look again on its own, leaving refreshes to whoever
    /// asks for them.
    pub fn registry_sync_interval(&self) -> Option<Duration> {
        match self
            .registry_sync_interval
            .as_deref()
            .unwrap_or("auto")
            .trim()
        {
            "always" => Some(Duration::ZERO),
            "never" => None,
            "auto" => Some(DEFAULT_REGISTRY_SYNC),
            written => parse_interval(written).or(Some(DEFAULT_REGISTRY_SYNC)),
        }
    }

    /// The registries to read, in the order they are trusted.
    ///
    /// Named registries win, then the single configured address, then the
    /// default one aeris ships knowing about.
    pub fn registries(&self) -> Vec<Source> {
        let named: Vec<Source> = self
            .registries
            .iter()
            .filter(|source| !source.url().trim().is_empty())
            .cloned()
            .collect();
        if !named.is_empty() {
            return named;
        }

        match self.registry_url.as_deref().map(str::trim) {
            Some(one) if !one.is_empty() => vec![Source::Url(one.to_string())],
            _ => vec![Source::Url(registry::DEFAULT_REGISTRY_URL.to_string())],
        }
    }

    /// Whether an adapter has been turned off.
    pub fn is_adapter_disabled(&self, id: &str) -> bool {
        self.disabled_adapters.iter().any(|s| s == id)
    }

    /// Turn an adapter on or off, without keeping duplicate ids.
    pub fn set_adapter_disabled(&mut self, id: &str, disabled: bool) {
        self.disabled_adapters.retain(|s| s != id);
        if disabled {
            self.disabled_adapters.push(id.to_string());
        }
    }

    /// The saved value of one setting for one adapter.
    pub fn get_adapter_setting(&self, adapter_id: &str, key: &str) -> Option<&str> {
        self.adapters
            .get(adapter_id)
            .and_then(|settings| settings.get(key))
            .map(|s| s.as_str())
    }

    /// Store one setting value for one adapter.
    pub fn set_adapter_setting(&mut self, adapter_id: &str, key: &str, value: &str) {
        self.adapters
            .entry(adapter_id.to_string())
            .or_default()
            .insert(key.to_string(), value.to_string());
    }

    /// Resolve the saved theme name, defaulting to the system preference.
    pub fn theme(&self) -> AppTheme {
        match self.theme.as_deref() {
            Some("light") => AppTheme::Light,
            Some("dark") => AppTheme::Dark,
            _ => AppTheme::System,
        }
    }

    /// Resolve the saved startup view, defaulting to the dashboard.
    pub fn startup_view(&self) -> View {
        match self.startup_view.as_deref() {
            Some("browse") => View::Browse,
            Some("installed") => View::Installed,
            Some("updates") => View::Updates,
            _ => View::Dashboard,
        }
    }
}

#[cfg(test)]
mod tests {
    //! Checks interval parsing, the special interval words and name fallbacks.

    use super::{AerisConfig, DEFAULT_REGISTRY_SYNC, parse_interval};
    use crate::theme::AppTheme;
    use std::time::Duration;

    /// A configuration with one registry sync interval written into it.
    fn with_interval(written: &str) -> AerisConfig {
        AerisConfig {
            registry_sync_interval: Some(written.to_string()),
            ..Default::default()
        }
    }

    /// Durations are read in seconds, minutes, hours and days.
    #[test]
    fn an_interval_is_read_the_way_it_is_written() {
        assert_eq!(parse_interval("90s"), Some(Duration::from_secs(90)));
        assert_eq!(parse_interval("30m"), Some(Duration::from_secs(1800)));
        assert_eq!(parse_interval("3h"), Some(Duration::from_secs(10_800)));
        assert_eq!(parse_interval("1d"), Some(Duration::from_secs(86_400)));
        assert_eq!(parse_interval("soon"), None);
        assert_eq!(parse_interval(""), None);
    }

    /// The interval words mean what they do in soar.
    #[test]
    fn the_words_mean_what_they_do_in_soar() {
        assert_eq!(
            with_interval("always").registry_sync_interval(),
            Some(Duration::ZERO)
        );
        assert_eq!(with_interval("never").registry_sync_interval(), None);
        assert_eq!(
            with_interval("auto").registry_sync_interval(),
            Some(DEFAULT_REGISTRY_SYNC)
        );
    }

    /// An absent or unreadable interval falls back to the default.
    #[test]
    fn saying_nothing_and_saying_nonsense_both_fall_back() {
        assert_eq!(
            AerisConfig::default().registry_sync_interval(),
            Some(DEFAULT_REGISTRY_SYNC)
        );
        assert_eq!(
            with_interval("whenever").registry_sync_interval(),
            Some(DEFAULT_REGISTRY_SYNC)
        );
    }

    /// Unknown theme and startup view names fall back to their defaults.
    #[test]
    fn unknown_theme_and_view_names_fall_back() {
        let config = AerisConfig {
            theme: Some("neon".to_string()),
            startup_view: Some("nowhere".to_string()),
            ..Default::default()
        };
        assert_eq!(config.theme(), AppTheme::System);
        assert_eq!(config.startup_view(), super::View::Dashboard);
    }

    /// Registries fall back from an empty list to one address, then the default.
    #[test]
    fn registry_choices_fall_back_in_trust_order() {
        use crate::core::registry::{DEFAULT_REGISTRY_URL, Source};

        let urls = |config: &AerisConfig| -> Vec<String> {
            config
                .registries()
                .iter()
                .map(|source| source.url().to_string())
                .collect()
        };

        assert_eq!(urls(&AerisConfig::default()), vec![DEFAULT_REGISTRY_URL]);

        let named = AerisConfig {
            registries: vec![Source::Url("https://example.invalid/r.toml".to_string())],
            registry_url: Some("https://ignored.invalid/r.toml".to_string()),
            ..Default::default()
        };
        assert_eq!(urls(&named), vec!["https://example.invalid/r.toml"]);

        let one_url = AerisConfig {
            registry_url: Some("https://one.invalid/r.toml".to_string()),
            ..Default::default()
        };
        assert_eq!(urls(&one_url), vec!["https://one.invalid/r.toml"]);
    }
}
