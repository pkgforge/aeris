//! The single Tokio runtime shared by the application's async adapters.

use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

/// The process-wide Tokio runtime, installed once by [`init`].
static TOKIO_RUNTIME: OnceLock<Runtime> = OnceLock::new();

/// Builds and installs the global multi-thread Tokio runtime.
///
/// # Panics
///
/// Panics with `Failed to create Tokio runtime` if the runtime cannot be
/// built, or with a message containing `Runtime already set` if [`init`] has
/// already succeeded.
pub fn init() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to create Tokio runtime");
    TOKIO_RUNTIME.set(runtime).expect("Runtime already set");
}

/// Installs the runtime if no caller has done so yet.
///
/// Tests that drive the timer-to-worker path share one process and race with
/// other tests that call [`init`] directly. A second `init` panics by design,
/// so this wrapper catches it and treats an already-installed runtime as the
/// state it wanted.
#[cfg(test)]
pub fn ensure_init() {
    let _ = std::panic::catch_unwind(init);
}

/// Spawns a task on the global Tokio runtime and returns its join handle.
///
/// # Panics
///
/// Panics with `Tokio runtime not initialized` if [`init`] has not been
/// called.
pub fn tokio_spawn<F, T>(f: F) -> JoinHandle<T>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    TOKIO_RUNTIME
        .get()
        .expect("Tokio runtime not initialized")
        .spawn(f)
}

/// Tests for the global runtime's public API.
#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the message carried by a caught panic payload, whatever its
    /// concrete type.
    fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
        if let Some(message) = payload.downcast_ref::<&str>() {
            message
        } else if let Some(message) = payload.downcast_ref::<String>() {
            message.as_str()
        } else {
            ""
        }
    }

    /// Exercises initialization, spawning and the double-init panic through
    /// the public API. The uninitialized panic is order-dependent: other
    /// tests may initialize the global runtime first, so it is checked only
    /// when this test owns the first initialization.
    #[test]
    fn runtime_public_api_sequence() {
        let was_initialized = TOKIO_RUNTIME.get().is_some();
        if !was_initialized {
            let uninitialized = match std::panic::catch_unwind(|| tokio_spawn(async {})) {
                Ok(_) => panic!("spawning before init should panic"),
                Err(payload) => payload,
            };
            assert!(
                panic_message(uninitialized.as_ref()).contains("Tokio runtime not initialized")
            );
            init();
        }

        let task = tokio_spawn(async { 6 * 7 });
        let value = TOKIO_RUNTIME
            .get()
            .expect("runtime missing")
            .block_on(task)
            .expect("task failed");
        assert_eq!(value, 42);

        let second_init = match std::panic::catch_unwind(|| init()) {
            Ok(()) => panic!("second init should panic"),
            Err(payload) => payload,
        };
        assert!(panic_message(second_init.as_ref()).contains("Runtime already set"));
    }
}
