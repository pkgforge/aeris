//! The window's shell: navigation, header, content dispatch and root keys.
//!
//! The shell owns the frame around the seven pages. It reads the state it is
//! given and builds elements; anything that has to change the state goes
//! through the UI sender carried in that state. The seven page helpers are
//! placeholders until the view tasks replace them, and the window controls
//! here are a local stand-in until T27 provides the real title bar.

use smudge::core::input::{Handled, Key};
use smudge::prelude::*;

use crate::app::{APP_NAME, AppMessage, AppState, EscapeTarget, UiSignals, View};
use crate::core::adapter_manager::AdapterManager;
use crate::core::capabilities::Capabilities;
use crate::styles::{font_size, spacing};

/// Builds the application's shell from the state handed to the build closure.
///
/// The sidebar sits at a fixed 200 logical pixels, the header fills the space
/// beside it, and the selected view's page fills what remains. A key that
/// reaches the root is offered to the Escape and Enter handlers in the order
/// section 6.8 sets, before it is allowed to bubble further.
pub fn view(state: &AppState, signals: &UiSignals) -> impl IntoElement + use<> {
    let question = signals.question.clone();
    let settings_edit = signals.settings_edit.clone();
    let manifest_edit = signals.manifest_edit.clone();
    let run_picker = signals.run_picker.clone();
    let confirm = signals.confirm_message.clone();
    let browse_selection = signals.browse_selection.clone();
    let installed_selection = signals.installed_selection.clone();
    let browse_detail = signals.browse_detail_open.clone();
    let sender = state.ui_sender.clone();
    let answer = signals.answer_input.clone();

    row()
        .child(sidebar(state, signals))
        .child(
            column()
                .child(header(state, signals))
                .child(content(signals)),
        )
        .on_key(move |event| {
            if !event.pressed || event.repeat {
                return Handled::No;
            }
            let context = KeyContext {
                question: question.get().is_some(),
                settings_edit: settings_edit.get().is_some(),
                manifest_edit: manifest_edit.get().is_some(),
                run_picker: run_picker.get().is_some(),
                confirm: confirm.get().is_some(),
                browse_selection: !browse_selection.get().is_empty(),
                installed_selection: !installed_selection.get().is_empty(),
                browse_detail: browse_detail.get(),
            };
            let action = match event.key {
                Key::Escape => escape_action(&context),
                Key::Enter => enter_action(&context),
                _ => KeyAction::Ignored,
            };
            dispatch_key_action(&action, &sender, &answer)
        })
}

/// Whether the Manifest destination belongs in the sidebar.
///
/// Every registered manager is considered, including one the person turned
/// off: a disabled manager still declares what it could do, and its manifest
/// page stays reachable while it is off.
pub fn manifest_visible(state: &AppState) -> bool {
    any_capability(&state.adapter_manager, |capabilities| {
        capabilities.supports_declarative
    })
}

/// Whether the header offers a switch between the user and system scopes.
///
/// The toggle is worth showing only when one enabled manager offers the user
/// scope and one enabled manager offers the system scope, as
/// `any_adapter_works_in` does in the source. A manager the person turned off
/// has no say, even though it is still listed in the sidebar.
pub fn mode_toggle_visible(state: &AppState) -> bool {
    let enabled = state.adapter_manager.enabled_adapters();
    enabled
        .iter()
        .any(|info| info.capabilities.supports_user_packages)
        && enabled
            .iter()
            .any(|info| info.capabilities.supports_system_packages)
}

/// Stands in for the window controls until T27 supplies the real title bar.
///
/// The shell calls this in the header so the frame is complete while the
/// title bar task lands. T27 replaces this function with the one in
/// `views::titlebar`; nothing outside this module depends on it.
fn window_controls() -> impl IntoElement {
    row().child(button("Close"))
}

/// Builds the 200 pixel navigation rail.
///
/// The active destination is styled as the primary action; every other
/// destination is a plain button. Manifest is appended only when a manager
/// declares declarative support, and Settings is always last.
fn sidebar(state: &AppState, signals: &UiSignals) -> impl IntoElement {
    use smudge::core::element::for_each;

    let sender = state.ui_sender.clone();
    let current = signals.current_view.clone();
    let manifest_visible = signals.manifest_visible.clone();

    column()
        .width(px(200.0))
        .background(ColorToken::SURFACE)
        .child(
            label(APP_NAME)
                .text_size(font_size::TITLE)
                .weight(FontWeight::BOLD),
        )
        .child(for_each(
            move || nav_items(manifest_visible.get()),
            |(view, _)| *view as u8,
            move |(view, name)| {
                let selected = current.clone();
                let active = selected.clone();
                let active_sender = sender.clone();
                let plain_sender = sender.clone();
                column()
                    .child(show(
                        move || active.get() == view,
                        move || {
                            let sender = active_sender.clone();
                            button(name).primary().on_press(move || {
                                if let Some(sender) = &sender {
                                    let _ = sender.send(AppMessage::SetView { view });
                                }
                            })
                        },
                    ))
                    .child(show(
                        move || selected.get() != view,
                        move || {
                            let sender = plain_sender.clone();
                            button(name).on_press(move || {
                                if let Some(sender) = &sender {
                                    let _ = sender.send(AppMessage::SetView { view });
                                }
                            })
                        },
                    ))
            },
        ))
}

/// Builds the header beside the navigation rail.
///
/// It names the current destination, shows what work is in flight, reports a
/// batch's progress, offers the scope switch when it applies, and ends with
/// the window controls.
fn header(state: &AppState, signals: &UiSignals) -> impl IntoElement {
    let mut trailing = row().gap(Size {
        width: spacing::MD,
        height: spacing::MD,
    });

    let operation = signals.active_operation.clone();
    let operation_for_build = operation.clone();
    trailing = trailing.child(show(
        move || operation.get().is_some(),
        move || {
            let operation = operation_for_build.clone();
            label(move || {
                operation
                    .get()
                    .map(|line| format!("{}: {}", line.operation, line.status))
                    .unwrap_or_default()
            })
            .text_size(font_size::CAPTION)
        },
    ));

    let batch = signals.batch_progress.clone();
    let batch_for_build = batch.clone();
    trailing = trailing.child(show(
        move || batch.get().is_some(),
        move || {
            let batch = batch_for_build.clone();
            label(move || {
                batch
                    .get()
                    .map(|line| {
                        batch_progress_text(
                            &line.adapter_id,
                            line.completed,
                            line.total,
                            line.failed,
                        )
                    })
                    .unwrap_or_default()
            })
            .text_size(font_size::CAPTION)
        },
    ));

    let toggle = signals.mode_toggle_visible.clone();
    let mode = signals.current_mode.clone();
    let toggle_sender = state.ui_sender.clone();
    trailing = trailing.child(show(
        move || toggle.get(),
        move || {
            let toggle_sender = toggle_sender.clone();
            let mode = mode.clone();
            button(move || mode.get().to_string()).on_press(move || {
                if let Some(sender) = &toggle_sender {
                    let _ = sender.send(AppMessage::ToggleMode);
                }
            })
        },
    ));

    let view = signals.current_view.clone();
    row()
        .child(label(move || view.get().to_string()).text_size(font_size::HEADING))
        .child(trailing)
        .child(window_controls())
}

/// Builds the page area for the destination currently selected.
///
/// Each arm renders an empty panel named for its destination. The view tasks
/// replace these arms one at a time until T65 mounts all seven real pages.
fn content(signals: &UiSignals) -> AnyElement {
    let dashboard = signals.current_view.clone();
    let browse = signals.current_view.clone();
    let installed = signals.current_view.clone();
    let updates = signals.current_view.clone();
    let adapters = signals.current_view.clone();
    let manifest = signals.current_view.clone();
    let settings = signals.current_view.clone();
    column()
        .child(show(
            move || dashboard.get() == View::Dashboard,
            placeholder_dashboard,
        ))
        .child(show(
            move || browse.get() == View::Browse,
            placeholder_browse,
        ))
        .child(show(
            move || installed.get() == View::Installed,
            placeholder_installed,
        ))
        .child(show(
            move || updates.get() == View::Updates,
            placeholder_updates,
        ))
        .child(show(
            move || adapters.get() == View::AdapterInfo,
            placeholder_adapter_info,
        ))
        .child(show(
            move || manifest.get() == View::Manifest,
            placeholder_manifest,
        ))
        .child(show(
            move || settings.get() == View::Settings,
            placeholder_settings,
        ))
        .into_any()
}

/// Renders the empty Dashboard page.
fn placeholder_dashboard() -> AnyElement {
    panel().child(label(View::Dashboard.to_string())).into_any()
}

/// Renders the empty Browse page.
fn placeholder_browse() -> AnyElement {
    panel().child(label(View::Browse.to_string())).into_any()
}

/// Renders the empty Installed page.
fn placeholder_installed() -> AnyElement {
    panel().child(label(View::Installed.to_string())).into_any()
}

/// Renders the empty Updates page.
fn placeholder_updates() -> AnyElement {
    panel().child(label(View::Updates.to_string())).into_any()
}

/// Renders the empty Adapters page.
fn placeholder_adapter_info() -> AnyElement {
    panel()
        .child(label(View::AdapterInfo.to_string()))
        .into_any()
}

/// Renders the empty Manifest page.
fn placeholder_manifest() -> AnyElement {
    panel().child(label(View::Manifest.to_string())).into_any()
}

/// Renders the empty Settings page.
fn placeholder_settings() -> AnyElement {
    panel().child(label(View::Settings.to_string())).into_any()
}

/// Lists the destinations in the order the navigation rail shows them.
fn nav_items(manifest_visible: bool) -> Vec<(View, &'static str)> {
    let mut items = vec![
        (View::Dashboard, "Dashboard"),
        (View::Browse, "Browse"),
        (View::Installed, "Installed"),
        (View::Updates, "Updates"),
        (View::AdapterInfo, "Adapters"),
    ];
    if manifest_visible {
        items.push((View::Manifest, "Manifest"));
    }
    items.push((View::Settings, "Settings"));
    items
}

/// Writes one batch's counts in the words the header uses.
fn batch_progress_text(adapter_id: &str, completed: u32, total: u32, failed: u32) -> String {
    if failed > 0 {
        format!("{adapter_id} batch: {completed}/{total} ({failed} failed)")
    } else {
        format!("{adapter_id} batch: {completed}/{total}")
    }
}

/// Tests whether any registered adapter declares a capability.
fn any_capability(manager: &AdapterManager, accepts: impl Fn(&Capabilities) -> bool) -> bool {
    manager
        .list_adapters()
        .iter()
        .any(|info| accepts(&info.capabilities))
}

/// The overlay and selection flags the root key handlers decide from.
///
/// A snapshot is taken when the shell is built, so a key handler needs no
/// borrow of the application state living past that call.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyContext {
    /// Whether a manager is waiting for an answer.
    pub question: bool,
    /// Whether a settings editor is open.
    pub settings_edit: bool,
    /// Whether a manifest editor is open.
    pub manifest_edit: bool,
    /// Whether the run picker is open.
    pub run_picker: bool,
    /// Whether a confirmation is awaiting a decision.
    pub confirm: bool,
    /// Whether browse results are selected.
    pub browse_selection: bool,
    /// Whether installed packages are selected.
    pub installed_selection: bool,
    /// Whether a browse detail panel is open.
    pub browse_detail: bool,
}

impl KeyContext {
    /// Reads the flags from the state the shell was built with.
    pub fn from_state(state: &AppState) -> Self {
        Self {
            question: state.question.is_some(),
            settings_edit: state.settings_state.edit.is_some(),
            manifest_edit: state.manifest_state.edit.is_some(),
            run_picker: state.run_picker.is_some(),
            confirm: state.confirm_dialog.is_some(),
            browse_selection: !state.browse_state.selected.is_empty(),
            installed_selection: !state.installed_state.selected.is_empty(),
            browse_detail: state.browse_state.selected_package.is_some(),
        }
    }
}

/// The decision a root key handler makes for one key press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Nothing open claimed the key.
    Ignored,
    /// The waiting question is being answered from the typed text.
    AnswerQuestion,
    /// The waiting question is closed without an answer.
    DismissQuestion,
    /// The settings editor is dismissed.
    CloseSettingsEdit,
    /// The manifest editor is dismissed.
    CloseManifestEdit,
    /// The run picker is dismissed.
    CloseRunPicker,
    /// The confirmation is declined.
    DismissConfirm,
    /// The browse selection is cleared.
    ClearBrowseSelection,
    /// The installed selection is cleared.
    ClearInstalledSelection,
    /// The browse detail panel is closed.
    CloseBrowseDetail,
    /// The open confirmation is accepted.
    Confirm,
}

/// Chooses the Escape action in the fixed priority order of section 6.8.
pub fn escape_action(context: &KeyContext) -> KeyAction {
    if context.question {
        KeyAction::DismissQuestion
    } else if context.settings_edit {
        KeyAction::CloseSettingsEdit
    } else if context.manifest_edit {
        KeyAction::CloseManifestEdit
    } else if context.run_picker {
        KeyAction::CloseRunPicker
    } else if context.confirm {
        KeyAction::DismissConfirm
    } else if context.browse_selection {
        KeyAction::ClearBrowseSelection
    } else if context.installed_selection {
        KeyAction::ClearInstalledSelection
    } else if context.browse_detail {
        KeyAction::CloseBrowseDetail
    } else {
        KeyAction::Ignored
    }
}

/// Chooses the Enter action: the waiting question first, then confirmation.
pub fn enter_action(context: &KeyContext) -> KeyAction {
    if context.question {
        KeyAction::AnswerQuestion
    } else if context.confirm {
        KeyAction::Confirm
    } else {
        KeyAction::Ignored
    }
}

/// Sends the message a key action needs and reports whether the key was taken.
///
/// A dismissed question sends an empty answer through the existing
/// `QuestionAnswer` message. The other dismissals and clearings go through
/// `DismissEscape`, which the message pump applies to the state. Every action
/// the root names has a message, so taking the key always changes something.
fn dispatch_key_action(
    action: &KeyAction,
    sender: &Option<smudge::core::channel::UiSender<AppMessage>>,
    answer: &RwSignal<String>,
) -> Handled {
    let message = match action {
        KeyAction::Ignored => return Handled::No,
        KeyAction::AnswerQuestion => {
            let said = answer.get();
            Some(AppMessage::QuestionAnswer {
                answer: said.trim().to_string(),
            })
        }
        KeyAction::DismissQuestion => Some(AppMessage::QuestionAnswer {
            answer: String::new(),
        }),
        KeyAction::DismissConfirm => Some(AppMessage::ConfirmAnswer { accepted: false }),
        KeyAction::Confirm => Some(AppMessage::ConfirmAnswer { accepted: true }),
        KeyAction::CloseSettingsEdit => Some(AppMessage::DismissEscape {
            item: EscapeTarget::SettingsEdit,
        }),
        KeyAction::CloseManifestEdit => Some(AppMessage::DismissEscape {
            item: EscapeTarget::ManifestEdit,
        }),
        KeyAction::CloseRunPicker => Some(AppMessage::DismissEscape {
            item: EscapeTarget::RunPicker,
        }),
        KeyAction::ClearBrowseSelection => Some(AppMessage::DismissEscape {
            item: EscapeTarget::BrowseSelection,
        }),
        KeyAction::ClearInstalledSelection => Some(AppMessage::DismissEscape {
            item: EscapeTarget::InstalledSelection,
        }),
        KeyAction::CloseBrowseDetail => Some(AppMessage::DismissEscape {
            item: EscapeTarget::BrowseDetail,
        }),
    };
    if let (Some(sender), Some(message)) = (sender, message) {
        let _ = sender.send(message);
    }
    Handled::Yes
}

#[cfg(test)]
mod tests {
    //! The sidebar predicates, the key priority and the stub dispatch count.

    use super::*;
    use std::sync::Arc;

    use crate::core::adapter::{Adapter, AdapterInfo};
    use crate::core::package::{InstallResult, InstalledPackage, Package, Update};
    use crate::core::privilege::PackageMode;

    /// An adapter carrying only an identity and its capabilities.
    struct StubAdapter(AdapterInfo);

    #[async_trait::async_trait]
    impl Adapter for StubAdapter {
        fn info(&self) -> &AdapterInfo {
            &self.0
        }

        fn capabilities(&self) -> &Capabilities {
            &self.0.capabilities
        }

        async fn search(
            &self,
            _: &str,
            _: Option<usize>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<Package>> {
            Ok(Vec::new())
        }

        async fn install(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstallResult>> {
            Ok(Vec::new())
        }

        async fn remove(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<()> {
            Ok(())
        }

        async fn update(
            &self,
            _: &[Package],
            _: Option<crate::core::adapter::ProgressSender>,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstallResult>> {
            Ok(Vec::new())
        }

        async fn list_installed(
            &self,
            _: PackageMode,
        ) -> crate::core::adapter::Result<Vec<InstalledPackage>> {
            Ok(Vec::new())
        }

        async fn list_updates(&self, _: PackageMode) -> crate::core::adapter::Result<Vec<Update>> {
            Ok(Vec::new())
        }
    }

    /// Builds an adapter identity with the requested capability flags.
    fn stub_info(id: &str, declarative: bool, user: bool, system: bool) -> AdapterInfo {
        let mut capabilities = Capabilities::default();
        capabilities.supports_declarative = declarative;
        capabilities.supports_user_packages = user;
        capabilities.supports_system_packages = system;
        AdapterInfo {
            id: id.into(),
            name: id.into(),
            version: "1.0".into(),
            manifest_version: "1".into(),
            capabilities,
            enabled: true,
            is_builtin: false,
            plugin_path: None,
            description: String::new(),
            icon: None,
        }
    }

    /// The Manifest item appears only when an adapter declares declarative support.
    #[test]
    fn manifest_item_follows_declarative_capability() {
        let mut state = AppState::default();
        assert!(!manifest_visible(&state));

        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info(
                "plain", false, true, false,
            ))));
        assert!(!manifest_visible(&state));

        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info(
                "declarative",
                true,
                false,
                false,
            ))));
        assert!(manifest_visible(&state));
    }

    /// The scope toggle needs one manager for each scope.
    #[test]
    fn mode_toggle_requires_both_scopes() {
        let mut state = AppState::default();
        assert!(!mode_toggle_visible(&state));

        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info("user", false, true, false))));
        assert!(!mode_toggle_visible(&state));

        state
            .adapter_manager
            .register(Arc::new(StubAdapter(stub_info(
                "system", false, false, true,
            ))));
        assert!(mode_toggle_visible(&state));

        state.adapter_manager.set_adapter_enabled("system", false);
        assert!(!mode_toggle_visible(&state));
    }

    /// Escape clears the topmost item in the order section 6.8 fixes.
    #[test]
    fn escape_follows_the_overlay_priority() {
        let mut context = KeyContext::default();
        assert_eq!(escape_action(&context), KeyAction::Ignored);

        context.question = true;
        context.settings_edit = true;
        assert_eq!(escape_action(&context), KeyAction::DismissQuestion);

        context.question = false;
        assert_eq!(escape_action(&context), KeyAction::CloseSettingsEdit);

        context.settings_edit = false;
        context.manifest_edit = true;
        assert_eq!(escape_action(&context), KeyAction::CloseManifestEdit);

        context.manifest_edit = false;
        context.run_picker = true;
        assert_eq!(escape_action(&context), KeyAction::CloseRunPicker);

        context.run_picker = false;
        context.confirm = true;
        assert_eq!(escape_action(&context), KeyAction::DismissConfirm);

        context.confirm = false;
        context.browse_selection = true;
        assert_eq!(escape_action(&context), KeyAction::ClearBrowseSelection);

        context.browse_selection = false;
        context.installed_selection = true;
        assert_eq!(escape_action(&context), KeyAction::ClearInstalledSelection);

        context.installed_selection = false;
        context.browse_detail = true;
        assert_eq!(escape_action(&context), KeyAction::CloseBrowseDetail);

        context.browse_detail = false;
        assert_eq!(escape_action(&context), KeyAction::Ignored);
    }

    /// Enter answers a waiting question before it confirms anything.
    #[test]
    fn enter_answers_the_question_before_confirming() {
        let mut context = KeyContext::default();
        assert_eq!(enter_action(&context), KeyAction::Ignored);

        context.confirm = true;
        assert_eq!(enter_action(&context), KeyAction::Confirm);

        context.question = true;
        assert_eq!(enter_action(&context), KeyAction::AnswerQuestion);

        context.question = false;
        assert_eq!(enter_action(&context), KeyAction::Confirm);
    }

    /// The key snapshot reads each overlay and selection from the state.
    #[test]
    fn key_context_reads_the_state_flags() {
        let state = AppState::default();
        let context = KeyContext::from_state(&state);
        assert!(!context.question);
        assert!(!context.settings_edit);
        assert!(!context.manifest_edit);
        assert!(!context.run_picker);
        assert!(!context.confirm);
        assert!(!context.browse_selection);
        assert!(!context.installed_selection);
        assert!(!context.browse_detail);
    }

    /// The dispatch still holds exactly seven stub arms.
    #[test]
    fn dispatch_has_seven_stub_arms() {
        let marker = concat!("fn ", "placeholder_");
        assert_eq!(include_str!("shell.rs").matches(marker).count(), 7);
    }

    /// The shell builds from a default state without touching a manager.
    #[test]
    fn view_builds_from_a_default_state() {
        let state = AppState::default();
        let signals = UiSignals::from_state(&state);
        let _ = view(&state, &signals);
    }
}
