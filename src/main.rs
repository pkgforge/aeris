//! Aeris, a desktop front end for the package managers you already have.

mod adapters;
mod app;
mod assets;
mod components;
mod config;
mod core;
mod manifest_file;
mod runtime;
mod styles;
mod theme;
mod views;
mod xdg;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use smudge::core::timer;
use smudge::prelude::*;

/// The directory unit tests keep their fixture files in.
///
/// It is the build's `target/tmp`, the same directory Cargo hands
/// integration tests, so fixtures stay on disk instead of in a RAM-backed
/// temporary directory.
#[cfg(test)]
fn test_scratch_dir() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tmp");
    std::fs::create_dir_all(&dir).expect("should make the test scratch directory");
    dir
}

/// The text size every label inherits unless it sets its own.
const DEFAULT_TEXT_SIZE: f32 = 16.0;

/// The line height every label inherits, as a multiple of its text size.
const DEFAULT_LINE_HEIGHT: f32 = 1.618;

/// Opens the one window and runs frames until the person closes it.
///
/// The Tokio runtime and logger start first, then the saved choices are read
/// to choose the palette. The application state lives in an `Rc<RefCell>`
/// because both the channel handler and the cleanup timer need to reach it.
/// The channel is created inside the build closure, where an application
/// owner is current, and its sender is installed into the state before the
/// root element is built.
fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    log::info!("Starting {}", app::APP_NAME);

    runtime::init();

    let aeris_config = config::AerisConfig::load();
    let theme_choice = aeris_config.theme();

    let state = Rc::new(RefCell::new(app::AppState::new()));
    let signals = Rc::new(app::UiSignals::from_state(&state.borrow()));

    let build_state = Rc::clone(&state);
    let build_signals = Rc::clone(&signals);
    let build = move || {
        let sender = smudge::core::channel::channel(app::message_handler(
            Rc::clone(&build_state),
            (*build_signals).clone(),
        ));
        build_state.borrow_mut().ui_sender = Some(sender);
        smudge::text::provide_text_style(smudge::text::TextStyle {
            size: DEFAULT_TEXT_SIZE,
            line_height: DEFAULT_LINE_HEIGHT,
            ..smudge::text::TextStyle::default()
        });
        app::view_with_signals(&build_state.borrow(), (*build_signals).clone())
    };

    let (system_sender, system_receiver) = std::sync::mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let mut last = theme::detect_system_dark_mode_now();
        let _ = system_sender.send(last);
        loop {
            std::thread::sleep(Duration::from_secs(2));
            let dark = theme::detect_system_dark_mode_now();
            if dark != last {
                last = dark;
                if system_sender.send(dark).is_err() {
                    break;
                }
            }
        }
    });

    let configure_state = Rc::clone(&state);
    let configure_signals = Rc::clone(&signals);
    let configure = move |app: &mut smudge::core::App| {
        app.set_theme(crate::theme::smudge_theme(theme_choice));
        let theme_signal = configure_signals.selected_theme.clone();
        let system_dark_signal = configure_signals.system_dark.clone();
        app.bind_theme(move || {
            crate::theme::smudge_theme_with(theme_signal.get(), system_dark_signal.get())
        });

        let system_dark_for_timer = configure_signals.system_dark.clone();
        timer::every(Duration::from_millis(100), move || {
            while let Ok(dark) = system_receiver.try_recv() {
                system_dark_for_timer.set(dark);
            }
            let mut current = configure_state.borrow_mut();
            let drained = app::drain_sources(&mut current);
            let ticked = app::tick(&mut current);
            let reconciled = configure_signals.reconcile(&mut current);
            if drained || ticked || reconciled {
                configure_signals.sync(&current);
            }
        })
        .detach();
    };

    if let Err(error) = smudge::window::run_with(
        WindowOptions {
            title: app::APP_NAME.to_string(),
            size: Size {
                width: 1024.0,
                height: 768.0,
            },
            clear_color: Color::rgb(0, 0, 0),
            decorations: false,
            min_size: Some(Size {
                width: 900.0,
                height: 600.0,
            }),
            app_id: Some(app::APP_ID.to_string()),
            ..WindowOptions::default()
        },
        build,
        configure,
    ) {
        log::error!("Window closed with an error: {error}");
    }
}
