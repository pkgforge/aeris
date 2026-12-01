//! The application's views: the pages drawn inside the main window.
//!
//! Each module owns one page's state and rendering. The manifest view's data
//! model lives here before the adapters and application depend on it.

pub mod browse;
pub mod dashboard;
pub mod installed;
pub mod manifest;
pub mod settings;
pub mod titlebar;
pub mod updates;

pub mod output;
