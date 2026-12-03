//! Small widgets the views share: sized buttons, conditional children, list
//! rows and signal-backed inputs.
//!
//! Smudge inputs own their `RwSignal<String>` and handle their own keys, so
//! only small wrappers live here.

pub mod button;
pub mod list;
pub mod shown;
pub mod text_input;
