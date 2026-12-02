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

/// The close-window icon's bytes, so it can be drawn in a chosen colour.
pub const CLOSE_ICON_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/icons/close.svg"
));

/// The generic package icon's bytes, so it can be drawn in a chosen colour.
pub const PACKAGE_ICON_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/icons/package.svg"
));

/// Replaces the SVG's `currentColor` with a concrete colour.
pub fn svg_with_color(source: &[u8], color: &str) -> Vec<u8> {
    String::from_utf8_lossy(source)
        .replace("currentColor", color)
        .into_bytes()
}

/// The check mark drawn inside a selected package's box.
///
/// Embedded as bytes because the bundled font has no glyph for it reliably.
pub const CHECK_ICON: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12"><path d="M2 6.5 4.5 9 10 3.5" fill="none" stroke="#FFFFFF" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/></svg>"##;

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
