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
        let handler_state = Rc::clone(&build_state);
        let handler_signals = Rc::clone(&build_signals);
        let sender = smudge::core::channel::channel(move |message: app::AppMessage| {
            let mut current = handler_state.borrow_mut();
            app::apply(&mut current, message);
            handler_signals.reconcile(&mut current);
            handler_signals.sync(&current);
        });
        build_state.borrow_mut().ui_sender = Some(sender);
        app::view_with_signals(&build_state.borrow(), (*build_signals).clone())
    };

    let configure_state = Rc::clone(&state);
    let configure_signals = Rc::clone(&signals);
    let configure = move |app: &mut smudge::core::App| {
        app.set_theme(crate::theme::smudge_theme(theme_choice));

        timer::every(Duration::from_millis(100), move || {
            let mut current = configure_state.borrow_mut();
            app::drain_sources(&mut current);
            app::tick(&mut current);
            configure_signals.reconcile(&mut current);
            configure_signals.sync(&current);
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
