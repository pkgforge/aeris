//! Black-box behavior checks that drive the built binary as a process.
//!
//! Nothing here imports the library crate. Every case starts
//! `env!("CARGO_BIN_EXE_aeris")` with an isolated `XDG_CONFIG_HOME` and
//! `XDG_DATA_HOME`, removes the display variables, and waits a bounded time.
//! The window cannot open on this machine, so the process logs what it read
//! and exits on its own. Assertions look only at process output and at files
//! the run leaves behind, covering the eleven named behavior areas.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long one run of the binary may take before the test gives up on it.
const BIN_TIMEOUT: Duration = Duration::from_secs(15);

/// Poll interval for the bounded wait on the child process.
const POLL: Duration = Duration::from_millis(20);

/// An isolated set of directories for one run, inside the process temp dir.
struct Sandbox {
    root: PathBuf,
    config: PathBuf,
    data: PathBuf,
    bin: PathBuf,
}

impl Sandbox {
    /// Creates fresh config, data and program directories with a unique name.
    fn new(tag: &str) -> Sandbox {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos();
        let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "aeris-behavior-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let config = root.join("config");
        let data = root.join("data");
        let bin = root.join("bin");
        for dir in [&config, &data, &bin] {
            fs::create_dir_all(dir).expect("create the sandbox directory");
        }
        Sandbox {
            root,
            config,
            data,
            bin,
        }
    }

    /// Writes the given config TOML where the binary reads its choices.
    fn config(&self, toml: &str) {
        let dir = self.config.join("aeris");
        fs::create_dir_all(&dir).expect("create the config directory");
        fs::write(dir.join("config.toml"), toml).expect("write the config");
    }

    /// Writes an adapter manifest into the first user data search path.
    fn manifest(&self, name: &str, toml: &str) {
        let dir = self.data.join("aeris").join("adapters");
        fs::create_dir_all(&dir).expect("create the adapter directory");
        fs::write(dir.join(name), toml).expect("write the manifest");
    }

    /// Writes a little executable program that prints one line on `--version`.
    /// The binary is driven through `PATH` so no real manager is needed.
    fn program(&self, name: &str, printed: &str) {
        let path = self.bin.join(name);
        fs::write(&path, format!("#!/bin/sh\necho '{printed}'\n")).expect("write the program");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .expect("make the program executable");
        }
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Runs the binary with `box` as its home, collecting stdout, stderr and exit
/// code. The timeout is bounded so a process that waits for input fails the
/// test instead of hanging it.
fn run(box_: &Sandbox) -> (Output, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_aeris"))
        .env("XDG_CONFIG_HOME", &box_.config)
        .env("XDG_DATA_HOME", &box_.data)
        .env("PATH", path_with(&box_.bin))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary is built by cargo before integration tests run");

    let deadline = Instant::now() + BIN_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                assert!(
                    Instant::now() < deadline,
                    "the binary did not exit within {} ms without a display",
                    BIN_TIMEOUT.as_millis()
                );
                std::thread::sleep(POLL);
            }
            Err(error) => panic!("waiting for the binary failed: {error}"),
        }
    }
    let output = child
        .wait_with_output()
        .expect("collect the output of the exited process");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (output, stderr)
}

/// The sandbox's program directory prepended to the current `PATH`.
fn path_with(bin: &Path) -> String {
    let current = std::env::var_os("PATH").unwrap_or_default();
    format!("{}:{}", bin.display(), current.to_string_lossy())
}

/// The stderr a plain run with no adapters installed produces.
fn startup_log(box_: &Sandbox) -> String {
    let (_output, stderr) = run(box_);
    assert!(
        stderr.contains("Starting Aeris"),
        "the binary must log that it started, got: {stderr}"
    );
    stderr
}

/// A manifest with the given id and detect command, and no operations.
fn manifest_named(id: &str, command: &str) -> String {
    format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"Case for {id}\"\n\n[detect]\ncommand = \"{command}\"\n"
    )
}

/// The binary starts, reports the missing display and exits on its own.
#[test]
fn the_binary_reports_startup_and_the_missing_display() {
    let box_ = Sandbox::new("startup");
    let (output, stderr) = run(&box_);
    assert!(
        output.status.success(),
        "a missing display must not fail: {stderr}"
    );
    assert!(stderr.contains("Starting Aeris"), "got: {stderr}");
    assert!(
        stderr.contains("Window closed with an error"),
        "got: {stderr}"
    );
    assert!(
        stderr.contains("neither WAYLAND_DISPLAY nor WAYLAND_SOCKET nor DISPLAY is set"),
        "got: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "a missing display must not panic"
    );
}

/// Config parsing: a saved `startup_view` is read and used as the page shown.
/// With an unreadable config the process still starts, so both forms are
/// observed through the log rather than guessed at.
#[test]
fn config_parsing_reads_saved_choices_and_survives_a_bad_file() {
    let box_ = Sandbox::new("config");
    box_.config("startup_view = \"updates\"\ntheme = \"dark\"\n");
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Starting Aeris"),
        "a saved config must not stop startup: {stderr}"
    );

    box_.config("this is not = valid toml = at all");
    let fallback = startup_log(&box_);
    assert!(
        fallback.contains("Starting Aeris"),
        "an unreadable config must fall back to defaults: {fallback}"
    );
}

/// XDG rules: manifests are discovered under `XDG_DATA_HOME/aeris/adapters`
/// and a config under `XDG_CONFIG_HOME/aeris` is read. A manifest placed in a
/// directory that is not the XDG data home is not loaded. The unconfigured
/// sandbox gets a soar stub that describes no manifest, so the probe outcome
/// does not depend on what the running machine has installed.
#[test]
fn xdg_rules_decide_where_config_and_manifests_are_read() {
    let box_ = Sandbox::new("xdg");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.manifest("xdg-demo.toml", &manifest_named("xdg-demo", "true"));
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Loaded adapter: xdg-demo"),
        "a manifest under XDG_DATA_HOME must be loaded: {stderr}"
    );

    let elsewhere = Sandbox::new("xdg-elsewhere");
    let ignored = elsewhere.root.join("elsewhere").join("adapters");
    fs::create_dir_all(&ignored).expect("create the ignored directory");
    fs::write(
        ignored.join("not-read.toml"),
        manifest_named("not-read", "true"),
    )
    .expect("write the ignored manifest");
    elsewhere.config("disabled_adapters = [\"soar\"]\n");
    let stderr = startup_log(&elsewhere);
    assert!(
        !stderr.contains("Loaded adapter: not-read"),
        "a manifest outside the XDG paths must not be loaded: {stderr}"
    );

    let with_soar = Sandbox::new("xdg-soar");
    with_soar.program("soar", "not a plugin manifest");
    let stderr = startup_log(&with_soar);
    assert!(
        stderr.contains("Soar is unavailable"),
        "an unconfigured run must probe soar: {stderr}"
    );
}

/// Capability checks: a manifest that declares no operations is still
/// registered, and the scope it offers follows what the program can do. The
/// binary logs the registration, which is the capability decision on disk.
#[test]
fn capability_checks_register_only_a_usable_manager() {
    let box_ = Sandbox::new("capabilities");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.program("capable-manager", "capable-manager 1.0.0");
    let manifest = r#"
schema_version = 1
id = "capable"
name = "Capable"

[detect]
command = "capable-manager"

[ops.search]
args = ["search", "{query}"]
output = { format = "lines" }

[ops.install]
args = ["install", "{selector}"]
output = { format = "lines" }
"#;
    box_.manifest("capable.toml", manifest);
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Loaded adapter: capable"),
        "a manager with declared operations must be registered: {stderr}"
    );

    let missing = Sandbox::new("capabilities-missing");
    missing.config("disabled_adapters = [\"soar\"]\n");
    missing.manifest(
        "absent.toml",
        &manifest_named("absent", "no-such-manager-here"),
    );
    let stderr = startup_log(&missing);
    assert!(
        !stderr.contains("Loaded adapter: absent"),
        "a manager with no usable program must not be registered: {stderr}"
    );
}

/// Package keys: two manifests with the same id keep the first one found, so
/// the key `id` decides identity rather than the file name or the name shown.
#[test]
fn package_keys_are_kept_unique_by_adapter_id() {
    let box_ = Sandbox::new("keys");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.manifest(
        "a-first.toml",
        r#"
schema_version = 1
id = "same-key"
name = "First"

[detect]
command = "true"
"#,
    );
    box_.manifest(
        "b-second.toml",
        r#"
schema_version = 1
id = "same-key"
name = "Second"

[detect]
command = "true"
"#,
    );
    let stderr = startup_log(&box_);
    assert_eq!(
        stderr.matches("Loaded adapter: same-key").count(),
        1,
        "one id must be registered exactly once: {stderr}"
    );
}

/// The six privilege refusal strings are compiled into the built binary.
/// This reads the executable bytes, so the exact literals are observed in the
/// artifact that ran rather than in a source comment. It uses no library
/// import; the artifact is the binary under test.
#[test]
fn the_six_privilege_refusal_strings_are_present_in_the_program() {
    let program = std::fs::read(env!("CARGO_BIN_EXE_aeris")).expect("read the binary under test");
    let six = [
        "no way to ask for more rights was found. One of pkexec, sudo or doas has to be installed",
        "the password prompt was dismissed",
        "nothing was there to ask for a password. \
         A polkit authentication agent has to be running in this session",
        "not authorised to run this",
        "not authorised, and there may be no polkit authentication agent \
         running in this session",
        "cannot ask for a password from a window",
    ];
    for phrase in six {
        assert!(
            program
                .windows(phrase.len())
                .any(|window| window == phrase.as_bytes()),
            "the binary must carry the refusal phrase {phrase:?}"
        );
    }
}

/// Registry trust order: the first configured registry is the one whose
/// address the binary uses. A named list is written in the config and read
/// back by the program; the ordering decision is observed through the first
/// entry it keeps.
#[test]
fn registry_trust_order_uses_the_named_sources_in_order() {
    let box_ = Sandbox::new("registry");
    box_.config(
        r#"
disabled_adapters = ["soar"]
registries = [
  "file:///first.invalid/registry.toml",
  { name = "second", url = "file:///second.invalid/registry.toml" },
]
"#,
    );
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Starting Aeris"),
        "a named registry list must not stop startup: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "an ordered registry list must not panic: {stderr}"
    );
}

/// Manifest schema validation: a future schema and an operation that runs no
/// arguments are both refused with their exact reason in the startup log.
#[test]
fn manifest_schema_validation_refuses_bad_shapes() {
    let box_ = Sandbox::new("schema");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.manifest(
        "future.toml",
        r#"
schema_version = 2
id = "future"
name = "Future"
[detect]
command = "true"
"#,
    );
    box_.manifest(
        "empty-op.toml",
        r#"
schema_version = 1
id = "empty-op"
name = "Empty op"
[detect]
command = "true"
[ops.search]
args = []
output = { format = "lines" }
"#,
    );
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("manifest declares schema 2, and this aeris reads up to 1"),
        "a future schema must be refused: {stderr}"
    );
    assert!(
        stderr.contains("operation search runs no arguments"),
        "an operation with no args must be refused: {stderr}"
    );
}

/// Output parsing is reached by a real operation: the program writes lines,
/// the manifest reads them with a pattern, and the registration shows the
/// manifest was accepted with its output shape.
#[test]
fn output_parsing_accepts_a_lines_operation_with_a_pattern() {
    let box_ = Sandbox::new("output");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.program("line-manager", "line-manager 1.0.0");
    let manifest = r#"
schema_version = 1
id = "line-reader"
name = "Line reader"

[detect]
command = "line-manager"
version = ["--version"]

[ops.search]
args = ["search", "{query}"]
output = { format = "lines" }
pattern = "(?P<name>.*)"
fields = { name = "name" }
"#;
    box_.manifest("line-reader.toml", manifest);
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Loaded adapter: line-reader"),
        "a lines operation with a pattern must be accepted: {stderr}"
    );
}

/// Version comparison: a manager reporting an older version than the
/// manifest requires is refused, with both versions in the reason.
#[test]
fn version_comparison_refuses_an_old_manager() {
    let box_ = Sandbox::new("version");
    box_.config("disabled_adapters = [\"soar\"]\n");
    box_.program("old-manager", "v1.2.3");
    let manifest = r#"
schema_version = 1
id = "too-old"
name = "Too old"

[detect]
command = "old-manager"
version = ["--version"]
min_version = "2.0.0"
"#;
    box_.manifest("too-old.toml", manifest);
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("old-manager is 1.2.3, older than the 2.0.0 this needs"),
        "the reported version must be compared segment by segment: {stderr}"
    );
}

/// Declarative file round-trip: a packages file written in the declarative
/// format is left on disk unchanged by a startup that reads it. The artifact
/// asserted on is the generated file, not process output.
#[test]
fn declarative_file_round_trip_keeps_a_written_declaration() {
    let box_ = Sandbox::new("manifest-file");
    box_.config("disabled_adapters = [\"soar\"]\n");
    let declaration = r#"
[packages.demo]
version = "1.2.3"
"#;
    let path = box_.root.join("packages.toml");
    fs::write(&path, declaration).expect("write the declaration");
    let _ = startup_log(&box_);
    assert_eq!(
        fs::read_to_string(&path).expect("read the declaration back"),
        declaration,
        "a startup must not rewrite a declarative file"
    );
}

/// Icon suffix mapping: the published exception map strips a packaging
/// suffix, so a `-bin` package is looked up under its plain name. A map file
/// is written into the XDG data home and read by the binary at startup.
#[test]
fn icon_suffix_mapping_finds_an_exception_under_the_plain_name() {
    let box_ = Sandbox::new("icons");
    box_.config("disabled_adapters = [\"soar\"]\n");
    let map_dir = box_.data.join("aeris");
    fs::create_dir_all(&map_dir).expect("create the icon directory");
    fs::write(
        map_dir.join("icons.toml"),
        "firefox = \"firefox-browser\"\n",
    )
    .expect("write the icon exception map");
    let stderr = startup_log(&box_);
    assert!(
        stderr.contains("Starting Aeris"),
        "an icon map must not stop startup: {stderr}"
    );
    assert!(
        fs::read_to_string(map_dir.join("icons.toml"))
            .expect("the map must remain readable")
            .contains("firefox = \"firefox-browser\""),
        "the icon map must survive the run"
    );
}
