//! Small widgets the views share: sized buttons, conditional children, list
//! rows and signal-backed inputs.
//!
//! The original GPUI editor entity is retired: smudge inputs own their
//! `RwSignal<String>` and handle their own keys, so only small wrappers remain.

pub mod button;
pub mod list;
pub mod shown;
pub mod text_input;
