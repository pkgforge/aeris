//! Registries that offer adapters for installation, and their on-disk copies.
//!
//! A registry is a TOML listing of adapters. Sources are read in trust order:
//! the first one offering an adapter is the one that offers it.

use std::{fmt::Write, path::PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// The registry format this build reads.
///
/// A listing from a newer format is refused rather than read only in part. It
/// says nothing about the plugins inside, so adding one leaves this version
/// alone.
pub const REGISTRY_VERSION: u32 = 1;

/// The registry used when no other source is named.
pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/pkgforge/aeris-registry/main/registry.toml";

/// What the registry aeris ships knowing about is called.
pub const DEFAULT_REGISTRY_NAME: &str = "pkgforge";

/// A registry to read: where it is, and what to call it.
///
/// Written either as an address on its own or as a table naming it. The name
/// is what the interface shows, since an address is no label.
#[derive(Debug, Clone, serde::Serialize, Deserialize)]
#[serde(untagged)]
pub enum Source {
    /// An address with no name of its own.
    Url(String),
    /// An address together with the name it should be shown under.
    Named {
        /// The name shown in the interface.
        name: String,
        /// The address the listing is read from.
        url: String,
    },
}

impl Source {
    /// The address the listing is read from.
    pub fn url(&self) -> &str {
        match self {
            Source::Url(url) => url,
            Source::Named { url, .. } => url,
        }
    }

    /// What to call the listing.
    ///
    /// A named source keeps its name. An unnamed one uses the built-in name
    /// for the default address, the host for other addresses, and the file
    /// stem for paths and `file://` addresses.
    pub fn name(&self) -> String {
        match self {
            Source::Named { name, .. } => name.clone(),
            Source::Url(url) if url == DEFAULT_REGISTRY_URL => DEFAULT_REGISTRY_NAME.to_string(),
            Source::Url(url) => host_of(url),
        }
    }
}

/// The part of an address that stands in for its name.
fn host_of(url: &str) -> String {
    let file = || {
        std::path::Path::new(url)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| url.to_string())
    };

    match url.split_once("://") {
        None | Some(("file", _)) => file(),
        Some((_, rest)) => rest
            .split('/')
            .next()
            .filter(|host| !host.is_empty())
            .map(str::to_string)
            .unwrap_or_else(file),
    }
}

/// A registry listing and the plugins it offers.
#[derive(Debug, Deserialize)]
pub struct Registry {
    /// The version and update time declared by the listing.
    pub registry: RegistryMeta,
    /// The adapters on offer, defaulting to none.
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
}

/// The header of a registry listing.
#[derive(Debug, Deserialize)]
pub struct RegistryMeta {
    /// The format version the listing declares.
    pub version: u32,
    /// When the listing was published, as the listing states it.
    pub updated: String,
}

/// One adapter the registry offers, which is a manifest and nothing more.
#[derive(Debug, Clone, Deserialize)]
pub struct PluginEntry {
    /// The id the adapter is known by.
    pub id: String,
    /// The name shown in the interface.
    pub name: String,
    /// The version the registry offers.
    pub version: String,
    /// A short description of the adapter.
    pub description: String,
    /// Where the adapter's manifest can be read.
    pub manifest_url: String,
    /// The expected SHA-256 of the manifest, when the registry gives one.
    #[serde(default)]
    pub manifest_checksum_sha256: String,
    /// The adapter's repository, when the registry gives one.
    #[serde(default)]
    pub repo_url: String,
    /// What the registry it was read from is called. Filled in on the way past.
    #[serde(skip)]
    pub source: String,
}

/// The minimal manifest shape registry code needs before T11 provides the real parser.
struct PortableManifest {
    /// The id the adapter claims.
    pub id: String,
    /// The name the adapter claims.
    pub name: String,
    /// The version the adapter claims.
    pub version: String,
    /// The command that decides whether the adapter is usable.
    pub detect_command: String,
}

/// Where manifests written by hand are looked for, until T11 provides the real parser.
fn search_paths() -> Vec<PathBuf> {
    let mut paths = vec![crate::xdg::data_home().join("aeris").join("adapters")];
    paths.extend(
        crate::xdg::data_dirs()
            .into_iter()
            .map(|dir| dir.join("aeris").join("adapters")),
    );
    paths.push(PathBuf::from("./adapters"));
    paths
}

/// Read the manifest fields registry code uses, until T11 provides the real parser.
fn parse_manifest(text: &str) -> Result<PortableManifest, String> {
    let value: toml::Value =
        toml::from_str(text).map_err(|e| format!("could not read manifest: {e}"))?;

    let field = |key: &str| -> String {
        value
            .get(key)
            .and_then(toml::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };

    let id = field("id");
    let name = field("name");
    let version = field("version");
    let detect_command = value
        .get("detect")
        .and_then(|detect| detect.get("command"))
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_string();

    if id.is_empty() {
        return Err("manifest has no id".into());
    }
    if name.is_empty() {
        return Err("manifest has no name".into());
    }
    if detect_command.is_empty() {
        return Err("manifest has no detect.command".into());
    }

    Ok(PortableManifest {
        id,
        name,
        version,
        detect_command,
    })
}

/// Compare alphanumeric segments, with text comparison where both do not parse as numbers, until T12 provides the real version parser.
fn version_at_least(have: &str, want: &str) -> bool {
    let split = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|part| !part.is_empty())
            .map(|part| part.to_string())
            .collect()
    };

    let have = split(have);
    let want = split(want);

    for index in 0..have.len().max(want.len()) {
        let left = have.get(index);
        let right = want.get(index);

        let ordering = match (left, right) {
            (Some(l), Some(r)) => match (l.parse::<u64>(), r.parse::<u64>()) {
                (Ok(l), Ok(r)) => l.cmp(&r),
                _ => l.cmp(r),
            },
            (Some(_), None) => std::cmp::Ordering::Greater,
            (None, Some(_)) => std::cmp::Ordering::Less,
            (None, None) => std::cmp::Ordering::Equal,
        };

        match ordering {
            std::cmp::Ordering::Equal => continue,
            other => return other == std::cmp::Ordering::Greater,
        }
    }

    true
}

/// Where a manifest fetched from the registry is kept, which is the same
/// place a hand-written one goes.
fn adapter_path(id: &str) -> PathBuf {
    search_paths()
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("./adapters"))
        .join(format!("{id}.toml"))
}

/// Where the last registry that was read is kept.
///
/// The name is the first eight bytes of the SHA-256 of the source, rendered
/// as sixteen lowercase hex characters. A copy can be fetched again, so it
/// belongs with the caches.
fn cache_path(source: &str) -> PathBuf {
    let mut named = String::new();
    for byte in Sha256::digest(source.as_bytes()).iter().take(8) {
        let _ = write!(named, "{byte:02x}");
    }

    crate::xdg::cache_home()
        .join("aeris")
        .join(format!("registry-{named}.toml"))
}

/// The registry as it was last read, and when that was.
///
/// A listing from yesterday beats an empty page, so long as it is clear it
/// is from yesterday.
pub fn cached_registry(source: &str) -> Option<(Registry, std::time::SystemTime)> {
    let path = cache_path(source);
    let text = std::fs::read_to_string(&path).ok()?;
    let registry: Registry = toml::from_str(&text).ok()?;
    if registry.registry.version > REGISTRY_VERSION {
        return None;
    }

    let read_at = std::fs::metadata(&path).ok()?.modified().ok()?;

    Some((registry, read_at))
}

/// Whether the copy on disk is old enough to be worth replacing.
///
/// No copy at all counts as stale, and so does one whose age cannot be told.
pub fn cache_is_stale(source: &str, within: std::time::Duration) -> bool {
    let Some((_, read_at)) = cached_registry(source) else {
        return true;
    };

    read_at.elapsed().map(|age| age > within).unwrap_or(true)
}

/// Keep a copy of a registry that was read, when the cache can be written.
fn write_cache(source: &str, text: &str) {
    let path = cache_path(source);
    let wrote = path
        .parent()
        .map(std::fs::create_dir_all)
        .transpose()
        .and_then(|_| std::fs::write(&path, text));

    if let Err(e) = wrote {
        log::warn!("could not keep a copy of the registry: {e}");
    }
}

/// Read the registry from an HTTP(S) URL or a local path.
pub fn fetch_registry(url: &str) -> Result<Registry, String> {
    let body = read_text(url)?;
    let registry: Registry =
        toml::from_str(&body).map_err(|e| format!("Failed to parse registry: {e}"))?;

    if registry.registry.version > REGISTRY_VERSION {
        return Err(format!(
            "the registry is written in version {}, and this aeris reads up to {REGISTRY_VERSION}",
            registry.registry.version
        ));
    }

    write_cache(url, &body);

    Ok(registry)
}

/// Read every registry named, as one listing.
///
/// A registry named earlier is trusted first: where two offer the same
/// adapter, the earlier one is what is on offer and the later is left out. A
/// registry that cannot be read does not take the others down with it.
pub fn fetch_all(sources: &[Source]) -> (Vec<PluginEntry>, Vec<String>) {
    let mut listings = Vec::new();
    let mut errors = Vec::new();

    for source in sources {
        match fetch_registry(source.url()) {
            Ok(registry) => listings.push(from(&source.name(), registry.plugins)),
            Err(e) => errors.push(format!("{}: {e}", source.name())),
        }
    }

    (merge(listings), errors)
}

/// The registries already read, as one listing.
pub fn cached_all(sources: &[Source]) -> (Vec<PluginEntry>, Option<std::time::SystemTime>) {
    let mut listings = Vec::new();
    let mut oldest = None;

    for source in sources {
        let Some((registry, read_at)) = cached_registry(source.url()) else {
            continue;
        };
        listings.push(from(&source.name(), registry.plugins));
        oldest = Some(oldest.map_or(read_at, |seen: std::time::SystemTime| seen.min(read_at)));
    }

    (merge(listings), oldest)
}

/// Whether any of the registries is old enough to be worth reading again.
pub fn any_stale(sources: &[Source], within: std::time::Duration) -> bool {
    sources
        .iter()
        .any(|source| cache_is_stale(source.url(), within))
}

/// Name the plugins in a listing after the registry they were read from.
fn from(source: &str, plugins: Vec<PluginEntry>) -> Vec<PluginEntry> {
    plugins
        .into_iter()
        .map(|mut entry| {
            entry.source = source.to_string();
            entry
        })
        .collect()
}

/// Fold listings into one, keeping the first offer of each adapter.
pub fn merge(listings: Vec<Vec<PluginEntry>>) -> Vec<PluginEntry> {
    let mut seen: Vec<String> = Vec::new();
    let mut offered = Vec::new();

    for listing in listings {
        for entry in listing {
            if seen.iter().any(|id| *id == entry.id) {
                continue;
            }
            seen.push(entry.id.clone());
            offered.push(entry);
        }
    }

    offered
}

/// Fetch an adapter's manifest and put it where aeris looks for one.
///
/// The manifest is read and parsed before it is kept, and its checksum is
/// verified here when the registry names one. A mismatch or an id that does
/// not match the listing is refused.
pub fn download_plugin(entry: &PluginEntry) -> Result<PathBuf, String> {
    if entry.manifest_url.is_empty() {
        return Err(format!("{} offers no manifest", entry.id));
    }

    let manifest = read_bytes(&entry.manifest_url)?;
    if !entry.manifest_checksum_sha256.is_empty() {
        verify_checksum(&manifest, &entry.manifest_checksum_sha256)?;
    }

    let text = String::from_utf8(manifest)
        .map_err(|_| format!("{} sent a manifest that is not text", entry.id))?;
    let parsed = parse_manifest(&text).map_err(|e| format!("{}: {e}", entry.id))?;

    if parsed.id != entry.id {
        return Err(format!(
            "the registry calls this {} and the manifest calls it {}",
            entry.id, parsed.id
        ));
    }

    let path = adapter_path(&entry.id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create adapter dir: {e}"))?;
    }
    std::fs::write(&path, &text).map_err(|e| format!("Failed to write manifest: {e}"))?;

    Ok(path)
}

/// Remove the manifest installed for an adapter, when there is one.
pub fn remove_plugin(id: &str) -> Result<(), String> {
    let path = adapter_path(id);
    if !path.exists() {
        return Ok(());
    }

    std::fs::remove_file(&path).map_err(|e| format!("Failed to remove {}: {e}", path.display()))
}

/// The newer version an installed adapter could be updated to, if any.
pub fn update_for(entry: &PluginEntry) -> Option<String> {
    let installed = installed_plugin_version(&entry.id)?;

    (!entry.version.is_empty()
        && entry.version != installed
        && version_at_least(&entry.version, &installed))
    .then(|| entry.version.clone())
}

/// The command an adapter already on disk needs in order to work.
pub fn installed_needs(id: &str) -> Option<String> {
    let text = std::fs::read_to_string(adapter_path(id)).ok()?;
    let manifest = parse_manifest(&text).ok()?;

    Some(manifest.detect_command)
}

/// The version of an adapter already on disk, when its manifest gives one.
pub fn installed_plugin_version(id: &str) -> Option<String> {
    let text = std::fs::read_to_string(adapter_path(id)).ok()?;
    let manifest = parse_manifest(&text).ok()?;

    (!manifest.version.is_empty()).then_some(manifest.version)
}

/// Whether a source is fetched over HTTP rather than read from disk.
fn is_remote(source: &str) -> bool {
    source.starts_with("http://") || source.starts_with("https://")
}

/// Turn a source into a path, dropping a `file://` prefix and expanding `~`.
fn local_path(source: &str) -> PathBuf {
    let stripped = source.strip_prefix("file://").unwrap_or(source);
    shellexpand::tilde(stripped).to_string().into()
}

/// Read bytes from an HTTP(S) URL or a local file.
fn read_bytes(source: &str) -> Result<Vec<u8>, String> {
    if is_remote(source) {
        let resp = ureq::get(source)
            .call()
            .map_err(|e| format!("Download failed: {e}"))?;

        return resp
            .into_body()
            .read_to_vec()
            .map_err(|e| format!("Failed to read download body: {e}"));
    }

    let path = local_path(source);
    std::fs::read(&path).map_err(|e| format!("Failed to read {}: {e}", path.display()))
}

/// Read text from an HTTP(S) URL or a local file.
fn read_text(source: &str) -> Result<String, String> {
    let bytes = read_bytes(source)?;
    String::from_utf8(bytes).map_err(|e| format!("{source} is not valid UTF-8: {e}"))
}

/// Check a manifest's SHA-256 against the hex the registry gave.
fn verify_checksum(data: &[u8], expected_hex: &str) -> Result<(), String> {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let result = hasher.finalize();
    let mut actual_hex = String::with_capacity(64);
    for byte in result {
        write!(&mut actual_hex, "{byte:02x}").unwrap();
    }
    if actual_hex != expected_hex {
        return Err(format!(
            "Checksum mismatch: expected {expected_hex}, got {actual_hex}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Checks trust order, naming, source parsing, local reads and updates.

    use super::*;

    /// A plugin offer with empty fields apart from its id and version.
    fn offered(id: &str, version: &str) -> PluginEntry {
        PluginEntry {
            id: id.to_string(),
            name: id.to_string(),
            version: version.to_string(),
            description: String::new(),
            manifest_url: String::new(),
            manifest_checksum_sha256: String::new(),
            repo_url: String::new(),
            source: String::new(),
        }
    }

    /// A listing of offers named after the registry that made it.
    fn from_source(name: &str, ids: &[(&str, &str)]) -> Vec<PluginEntry> {
        from(
            name,
            ids.iter()
                .map(|(id, version)| offered(id, version))
                .collect(),
        )
    }

    /// The earlier registry wins where two offer the same adapter.
    #[test]
    fn the_registry_named_first_is_the_one_offering_an_adapter() {
        let merged = merge(vec![
            from_source("work", &[("am", "1.0.0"), ("internal", "2.0.0")]),
            from_source("pkgforge", &[("am", "9.9.9"), ("pacstall", "6.4.5")]),
        ]);

        let named: Vec<(&str, &str, &str)> = merged
            .iter()
            .map(|e| (e.id.as_str(), e.version.as_str(), e.source.as_str()))
            .collect();

        assert_eq!(
            named,
            [
                ("am", "1.0.0", "work"),
                ("internal", "2.0.0", "work"),
                ("pacstall", "6.4.5", "pkgforge"),
            ]
        );
    }

    /// A source is named after itself, the default, its host or its file.
    #[test]
    fn a_registry_is_named_after_itself_when_it_is_not_named() {
        assert_eq!(
            Source::Named {
                name: "work".into(),
                url: "https://example.invalid/r.toml".into(),
            }
            .name(),
            "work"
        );
        assert_eq!(
            Source::Url(DEFAULT_REGISTRY_URL.to_string()).name(),
            DEFAULT_REGISTRY_NAME
        );
        assert_eq!(
            Source::Url("https://adapters.example.invalid/r.toml".into()).name(),
            "adapters.example.invalid"
        );
        assert_eq!(
            Source::Url("/srv/aeris/internal.toml".into()).name(),
            "internal"
        );
        assert_eq!(Source::Url("file:///srv/r.toml".into()).name(), "r");
    }

    /// A source reads from either an address or a named table.
    #[test]
    fn a_registry_is_written_as_an_address_or_as_a_table() {
        /// The part of a configuration that names registries.
        #[derive(serde::Deserialize)]
        struct Config {
            /// The sources in the order they are trusted.
            registries: Vec<Source>,
        }

        let config: Config = toml::from_str(
            r#"
            registries = [
              "https://adapters.example.invalid/r.toml",
              { name = "work", url = "file:///srv/r.toml" },
            ]
            "#,
        )
        .expect("both forms should read");

        assert_eq!(config.registries[0].name(), "adapters.example.invalid");
        assert_eq!(config.registries[1].name(), "work");
        assert_eq!(config.registries[1].url(), "file:///srv/r.toml");
    }

    /// Install a manifest at the path registry code looks for it.
    fn install(id: &str, body: &str) {
        let path = adapter_path(id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// A minimal manifest naming an id and a version.
    fn manifest_saying(id: &str, version: &str) -> String {
        format!(
            r#"schema_version = 1
id = "{id}"
name = "Test"
version = "{version}"

[detect]
command = "true"
"#
        )
    }

    /// An adapter that is not installed offers no update.
    #[test]
    fn an_adapter_nobody_has_is_not_an_update() {
        assert_eq!(update_for(&offered("absent-adapter-test", "2.0")), None);
    }

    /// A newer registry version is offered; the same or older one is not.
    #[test]
    fn a_newer_version_in_the_registry_is_offered() {
        let id = "update-check-test";
        install(id, &manifest_saying(id, "1.0"));

        assert_eq!(update_for(&offered(id, "1.1")).as_deref(), Some("1.1"));
        assert_eq!(update_for(&offered(id, "1.0")), None);
        assert_eq!(update_for(&offered(id, "0.9")), None);

        let _ = std::fs::remove_file(adapter_path(id));
    }

    /// Only HTTP and HTTPS sources are remote.
    #[test]
    fn http_is_remote_and_a_path_is_not() {
        assert!(is_remote("https://example.com/registry.toml"));
        assert!(is_remote("http://example.com/registry.toml"));
        assert!(!is_remote("/etc/aeris/registry.toml"));
        assert!(!is_remote("./registry.toml"));
        assert!(!is_remote("file:///etc/aeris/registry.toml"));
    }

    /// A registry at a local path is read from disk.
    #[test]
    fn a_local_registry_is_read_from_disk() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("aeris-registry-{nanos}.toml"));
        std::fs::write(&path, "[registry]\nversion = 1\nupdated = \"now\"\n").unwrap();

        let registry = fetch_registry(path.to_str().unwrap()).expect("should read the registry");
        assert_eq!(registry.registry.version, 1);
        assert!(registry.plugins.is_empty());

        let _ = std::fs::remove_file(&path);
    }

    /// Reading a missing local registry explains why it failed.
    #[test]
    fn a_missing_local_registry_explains_itself() {
        let err = fetch_registry("/no/such/aeris-registry.toml")
            .expect_err("should not read a missing file");
        assert!(err.contains("Failed to read"), "{err}");
    }
}
