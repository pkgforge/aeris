//! The manifest that says how to drive a package manager as a command.
//!
//! An adapter written this way is data rather than code: it names the argv for
//! each operation and how to read what comes back. A manager that already
//! answers in JSON needs nothing more, which is why this is the common path and
//! a sandboxed plugin is the exception.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use serde::Deserialize;

/// The schema version this build reads.
///
/// A manifest declaring a newer one is refused rather than read in part: the
/// fields it gained are exactly the ones that would be ignored in silence.
pub const SCHEMA_VERSION: u32 = 1;

/// The operation that lists packages a manager knows about.
pub const OP_LIST: &str = "list";
/// The operation that lists packages already installed.
pub const OP_LIST_INSTALLED: &str = "list_installed";
/// The operation that lists installed packages with updates available.
pub const OP_LIST_UPDATES: &str = "list_updates";
/// The operation that searches for packages by name.
pub const OP_SEARCH: &str = "search";
/// The operation that describes a package available from the manager.
pub const OP_INFO: &str = "info";
/// Detail about a package as installed, for a manager whose installed listing
/// is thinner than what it knows.
pub const OP_INFO_INSTALLED: &str = "info_installed";
/// The operation that installs a package.
pub const OP_INSTALL: &str = "install";
/// The operation that removes a package.
pub const OP_REMOVE: &str = "remove";
/// The operation that updates one package.
pub const OP_UPDATE: &str = "update";
/// Update everything the manager holds, for a manager that offers that as a
/// command of its own rather than as an update naming no package.
pub const OP_UPDATE_ALL: &str = "update_all";
/// The operation that refreshes the manager's repositories.
pub const OP_SYNC: &str = "sync";
/// The operation that lists the manager's repositories.
pub const OP_LIST_REPOS: &str = "list_repos";
/// The operation that adds a repository.
pub const OP_ADD_REPO: &str = "add_repo";
/// The operation that removes a repository.
pub const OP_REMOVE_REPO: &str = "remove_repo";
/// The operation that enables or disables a repository.
pub const OP_SET_REPO_ENABLED: &str = "set_repo_enabled";
/// The operation that reports where the manager installs its files.
pub const OP_PATHS: &str = "paths";
/// The operation that prints a default configuration.
pub const OP_DEFAULT_CONFIG: &str = "default_config";
/// The operation that applies a declarative set of packages.
pub const OP_APPLY: &str = "apply";
/// The operation that prunes packages left out of a declarative set.
pub const OP_APPLY_PRUNE: &str = "apply_prune";
/// The operation that checks a declarative set without applying it.
pub const OP_APPLY_CHECK: &str = "apply_check";

/// The full description of one manager as a set of commands.
#[derive(Debug, Clone, Deserialize)]
pub struct CommandManifest {
    /// The schema revision this manifest is written in.
    pub schema_version: u32,
    /// The id the adapter is known by.
    pub id: String,
    /// The name shown in the interface.
    pub name: String,
    /// Which revision of this manifest it is, counting from 1. What the
    /// registry compares to decide an adapter has an update, so a fix to the
    /// manifest alone still reaches whoever has it.
    #[serde(default)]
    pub version: String,
    /// A short description of the manager.
    #[serde(default)]
    pub description: String,
    /// An icon naming the manager, when it has one.
    #[serde(default)]
    pub icon: Option<String>,
    /// Set when the manager writes colour, so output is cleaned before it is
    /// read. This is a property of the manager rather than of an operation.
    #[serde(default)]
    pub strip_ansi: bool,
    /// What a line looks like when the manager has failed, for one that says
    /// so in words and still exits as though nothing went wrong. Matching it
    /// fails the run whatever the exit status was.
    #[serde(default)]
    pub failure_pattern: Option<String>,
    /// How a package is named back to the manager, most specific first. The
    /// first template whose placeholders are all filled is used, so a manager
    /// that can qualify a name uses the qualified form and falls back to the
    /// bare one where it cannot.
    #[serde(default)]
    pub selector: Vec<String>,
    /// What decides whether the manager is usable at all.
    pub detect: Detect,
    /// How the manager acts on packages for everyone rather than for the
    /// person running it. Absent means it cannot, and the mode is not
    /// offered.
    pub system: Option<SystemMode>,
    /// Set when every operation acts system wide, as it does for a manager
    /// that has no per-user notion at all.
    #[serde(default)]
    pub system_only: bool,
    /// The settings the manager can be configured with, named as they appear
    /// in its own configuration file.
    #[serde(default)]
    pub config: Vec<Setting>,
    /// The named operations the manager supports and how to run each one.
    #[serde(default)]
    pub ops: HashMap<String, Op>,
}

/// One setting, described well enough to offer and to write back.
#[derive(Debug, Clone, Deserialize)]
pub struct Setting {
    /// The key this setting has in the manager's own configuration file.
    pub key: String,
    /// The label shown in the interface.
    pub label: String,
    /// The kind of control used to edit the setting.
    #[serde(rename = "type")]
    pub kind: SettingKind,
    /// Help text shown with the setting, when the manifest gives any.
    #[serde(default)]
    pub description: Option<String>,
    /// What to group this under, for a manager with more settings than fit
    /// on one screen.
    #[serde(default)]
    pub section: Option<String>,
    /// The value used when the manager has no configuration of its own.
    #[serde(default)]
    pub default: Option<toml::Value>,
    /// The choices, for a setting that only accepts some.
    #[serde(default)]
    pub options: Vec<String>,
}

/// The kind of control used to edit one setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    /// Free-form text.
    Text,
    /// An on or off switch.
    Toggle,
    /// A numeric value.
    Number,
    /// One value chosen from a fixed list.
    Select,
    /// A list of filesystem paths.
    PathList,
}

/// What changes when acting system wide.
///
/// Managers differ in how they say it: one takes a flag, another is a
/// different binary altogether, and a third only ever works this way.
#[derive(Debug, Clone, Deserialize)]
pub struct SystemMode {
    /// A different binary to run, for a manager that ships one per scope.
    #[serde(default)]
    pub command: Option<String>,
    /// Arguments put before the ones an operation names.
    #[serde(default)]
    pub args: Vec<String>,
    /// Whether this needs privileges the person running aeris does not have.
    #[serde(default)]
    pub elevate: bool,
}

/// What decides whether the manager is usable at all.
#[derive(Debug, Clone, Deserialize)]
pub struct Detect {
    /// The binary whose presence makes the manager usable.
    pub command: String,
    /// Arguments that make the manager print its version.
    #[serde(default)]
    pub version: Vec<String>,
    /// The oldest version that speaks the interface this manifest describes.
    #[serde(default)]
    pub min_version: Option<String>,
}

/// One named operation the manager can perform.
#[derive(Debug, Clone, Deserialize)]
pub struct Op {
    /// The argv run for this operation, with placeholders for its inputs.
    pub args: Vec<String>,
    /// How to read what the operation writes.
    pub output: Output,
    /// Maps a field aeris knows to the field the manager reports it under.
    #[serde(default)]
    pub fields: HashMap<String, String>,
    /// Maps the parts of a progress event, for a streaming operation.
    #[serde(default)]
    pub progress: HashMap<String, String>,
    /// Named captures pulled from each line, for the `lines` format.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Anything else worth showing, in the order it should be shown. Lets a
    /// manager surface what it knows without aeris having a name for it.
    #[serde(default)]
    pub extra: Vec<Extra>,
    /// Whether this operation only works with a terminal on the other end.
    /// Some managers hide a cursor or read the terminal's settings even when
    /// all they are doing is answering a question, and give up without one.
    #[serde(default)]
    pub needs_terminal: bool,
    /// Whether to ask for privilege for this operation in particular. Left
    /// unset, the scope decides, which is right for anything that writes and
    /// wrong for a question that happens to be asked of a system manager.
    #[serde(default)]
    pub elevate: Option<bool>,
}

/// One more thing a manager reports, and what to call it.
#[derive(Debug, Clone, Deserialize)]
pub struct Extra {
    /// The label shown in the interface.
    pub label: String,
    /// The name the manager reports it under.
    pub field: String,
}

/// How to read what an operation writes.
#[derive(Debug, Clone, Deserialize)]
pub struct Output {
    /// The format the manager writes its records in.
    pub format: Format,
    /// Which part of a JSON document holds the records, as a path such as
    /// `$.items[*]`. Only field access and a trailing `[*]` are understood.
    #[serde(default)]
    pub select: Option<String>,
    /// Lines to drop before reading, for a manager that prints a header.
    #[serde(default)]
    pub skip_header: usize,
    /// What separates a name from its value, for the `keyvalue` format.
    /// Defaults to a colon.
    #[serde(default)]
    pub separator: Option<String>,
}

/// The format an operation writes its output in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// One JSON document holding every record.
    Json,
    /// One JSON object per line, written as the work happens.
    Ndjson,
    /// Plain text, read with `pattern`.
    Lines,
    /// Plain text describing one thing, a name and a value to a line. What a
    /// manager prints when asked about a single package.
    KeyValue,
}

impl CommandManifest {
    /// Look up one named operation, when the manager supports it.
    pub fn op(&self, name: &str) -> Option<&Op> {
        self.ops.get(name)
    }

    /// Refuse a manifest that cannot be driven safely.
    fn validate(&self) -> Result<(), String> {
        if self.schema_version == 0 || self.schema_version > SCHEMA_VERSION {
            return Err(format!(
                "manifest declares schema {}, and this aeris reads up to {SCHEMA_VERSION}",
                self.schema_version
            ));
        }
        if self.id.is_empty() {
            return Err("manifest has no id".into());
        }
        if self.name.is_empty() {
            return Err("manifest has no name".into());
        }
        if self.detect.command.is_empty() {
            return Err("manifest has no detect.command".into());
        }

        for (name, op) in &self.ops {
            if op.args.is_empty() {
                return Err(format!("operation {name} runs no arguments"));
            }
            if let Some(pattern) = &op.pattern {
                regex::Regex::new(pattern)
                    .map_err(|e| format!("operation {name} has an unreadable pattern: {e}"))?;
            } else if op.output.format == Format::Lines && !op.fields.is_empty() {
                return Err(format!("operation {name} reads lines but has no pattern"));
            }
        }

        Ok(())
    }
}

/// Read a manifest from TOML text, refusing one that cannot be driven.
pub fn parse(text: &str) -> Result<CommandManifest, String> {
    let manifest: CommandManifest =
        toml::from_str(text).map_err(|e| format!("could not read manifest: {e}"))?;
    manifest.validate()?;
    Ok(manifest)
}

/// Read a manifest from a file on disk.
pub fn load(path: &Path) -> Result<CommandManifest, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    parse(&text)
}

/// Where a manifest written by hand is looked for.
///
/// The first entry is also where a manifest installed from the registry is
/// written, so what a person installs always outranks what a package did.
pub fn search_paths() -> Vec<PathBuf> {
    let mut paths = vec![crate::xdg::data_home().join("aeris/adapters")];
    paths.extend(
        crate::xdg::data_dirs()
            .into_iter()
            .map(|dir| dir.join("aeris/adapters")),
    );
    paths.push(PathBuf::from("./adapters"));
    paths
}

/// Read every manifest found on disk, keeping the first of any repeated id.
pub fn discover() -> Vec<(PathBuf, CommandManifest)> {
    let mut found: Vec<(PathBuf, CommandManifest)> = Vec::new();

    for dir in search_paths() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|ext| ext != "toml") {
                continue;
            }

            match load(&path) {
                Ok(manifest) => {
                    if found.iter().any(|(_, m)| m.id == manifest.id) {
                        log::debug!(
                            "ignoring {}: an adapter named {} was already found",
                            path.display(),
                            manifest.id
                        );
                        continue;
                    }
                    found.push((path, manifest));
                }
                Err(e) => log::warn!("{}: {e}", path.display()),
            }
        }
    }

    found
}

#[cfg(test)]
mod tests {
    //! Checks that a manifest reads, and that the bad shapes are refused.

    use super::*;

    /// A manifest with one search operation and nothing else.
    const MINIMAL: &str = r#"
schema_version = 1
id = "demo"
name = "Demo"

[detect]
command = "demo"

[ops.search]
args = ["search", "{query}"]
output = { format = "json", select = "$.items[*]" }
fields = { name = "name" }
"#;

    /// A manifest with all its required fields reads and finds its operation.
    #[test]
    fn a_minimal_manifest_reads() {
        let manifest = parse(MINIMAL).expect("should read");
        assert_eq!(manifest.id, "demo");
        assert!(manifest.op(OP_SEARCH).is_some());
        assert!(manifest.op(OP_INSTALL).is_none());
    }

    /// A manifest declaring a newer schema is refused.
    #[test]
    fn a_newer_schema_is_refused() {
        let text = MINIMAL.replace("schema_version = 1", "schema_version = 2");
        let err = parse(&text).expect_err("should refuse");
        assert!(err.contains("schema 2"), "{err}");
    }

    /// A lines operation that reads fields needs a pattern.
    #[test]
    fn an_operation_reading_records_from_lines_needs_a_pattern() {
        let text = MINIMAL.replace(
            r#"output = { format = "json", select = "$.items[*]" }"#,
            r#"output = { format = "lines" }"#,
        );
        let err = parse(&text).expect_err("should refuse");
        assert!(err.contains("no pattern"), "{err}");
    }

    /// An operation that only runs needs no pattern.
    #[test]
    fn an_operation_that_only_runs_needs_no_pattern() {
        let text = MINIMAL.replace(
            r#"[ops.search]
args = ["search", "{query}"]
output = { format = "json", select = "$.items[*]" }
fields = { name = "name" }"#,
            r#"[ops.install]
args = ["install", "{selector}"]
output = { format = "lines" }"#,
        );
        parse(&text).expect("should accept");
    }

    /// A pattern that regex cannot read is refused.
    #[test]
    fn an_unreadable_pattern_is_refused() {
        let text = MINIMAL.replace(
            r#"output = { format = "json", select = "$.items[*]" }"#,
            r#"output = { format = "lines" }
pattern = "(?P<name>""#,
        );
        let err = parse(&text).expect_err("should refuse");
        assert!(err.contains("unreadable pattern"), "{err}");
    }
}
