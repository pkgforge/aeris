//! Signal-backed text input helpers used by the views.
//!
//! The original GPUI editor entity is retired: smudge inputs own their
//! `RwSignal<String>` and handle their own keys, so only small wrappers remain.

pub mod text_input;
