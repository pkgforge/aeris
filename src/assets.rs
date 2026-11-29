//! Paths to the vector assets the application draws.
//!
//! Resolved from the directory holding the manifest, so the paths stay
//! absolute no matter where the application is started.

/// The path to the close-window icon.
pub const CLOSE_ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/close.svg");

/// The path to the generic package icon.
pub const PACKAGE_ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons/package.svg");

/// The path to the application's own logo.
pub const APP_ICON: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/aeris.svg");

#[cfg(test)]
mod tests {
    use super::{APP_ICON, CLOSE_ICON, PACKAGE_ICON};
    use std::path::Path;

    #[test]
    fn all_asset_paths_resolve_to_existing_files() {
        for path in [CLOSE_ICON, PACKAGE_ICON, APP_ICON] {
            let path = Path::new(path);
            assert!(path.is_absolute(), "path is not absolute: {path:?}");
            assert!(path.exists(), "asset file does not exist: {path:?}");
        }
    }
}
