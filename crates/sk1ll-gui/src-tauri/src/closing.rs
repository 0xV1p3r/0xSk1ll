//! Closing the window while the page has unsaved text or its work is still running. WebKitGTK never runs
//! `beforeunload` for a window that closes, and Tauri's own `onCloseRequested` would need a
//! window permission and leaves a hung page unclosable. So the close is held here: the page
//! only answers [`CLOSE_REQUESTED_EVENT`] with its [`EditState`], and the app asks the user.
//!
//! The update's restart exits the app without a close request, so it never asks a second time.
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Asks the page for its [`EditState`], which it sends with the `close_state` command.
pub const CLOSE_REQUESTED_EVENT: &str = "window-close-requested";
/// A page that hasn't answered by then hangs, crashed, or waits on a question of its own.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// What the page would lose: text typed in the file editor or a dialog, or work it still runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditState {
    Clean,
    Dirty,
    Saving,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    Unsaved,
    Saving,
    NotResponding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Nothing to do: the window stays as it is.
    Stay,
    Close,
    /// Ask the page, and call [`Guard::timed_out`] with this number later.
    AskPage(u64),
    AskUser(Question),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// No page listens yet, so there is no text to lose either.
    #[default]
    Unguarded,
    Open,
    AskingPage(u64),
    AskingUser,
}

/// Decides what a close request does; one per window.
#[derive(Debug, Default)]
pub struct Guard {
    phase: Phase,
    requests: u64,
}

impl Guard {
    pub fn requested(&mut self) -> Step {
        match self.phase {
            Phase::Unguarded => Step::Close,
            Phase::Open => {
                self.requests += 1;
                self.phase = Phase::AskingPage(self.requests);
                Step::AskPage(self.requests)
            }
            Phase::AskingPage(_) | Phase::AskingUser => Step::Stay,
        }
    }

    /// The page reported its state: once when it starts listening, then for every request.
    pub fn answered(&mut self, state: EditState) -> Step {
        match (self.phase, state) {
            (Phase::Unguarded, _) => {
                self.phase = Phase::Open;
                Step::Stay
            }
            (Phase::AskingPage(_), EditState::Clean) => Step::Close,
            (Phase::AskingPage(_), EditState::Dirty) => self.ask(Question::Unsaved),
            (Phase::AskingPage(_), EditState::Saving) => self.ask(Question::Saving),
            (Phase::Open | Phase::AskingUser, _) => Step::Stay,
        }
    }

    pub fn timed_out(&mut self, request: u64) -> Step {
        if self.phase == Phase::AskingPage(request) { self.ask(Question::NotResponding) } else { Step::Stay }
    }

    pub fn decided(&mut self, close: bool) -> Step {
        self.phase = Phase::Open;
        if close { Step::Close } else { Step::Stay }
    }

    fn ask(&mut self, question: Question) -> Step {
        self.phase = Phase::AskingUser;
        Step::AskUser(question)
    }
}

#[derive(Default)]
pub struct Closing(Mutex<Guard>);

fn advance<R: Runtime>(app: &AppHandle<R>, event: impl FnOnce(&mut Guard) -> Step) -> Step {
    event(&mut app.state::<Closing>().0.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Holds this window's close requests while the page may have unsaved text.
pub fn guard<R: Runtime>(window: &WebviewWindow<R>) {
    let held = window.clone();
    window.on_window_event(move |event| {
        let WindowEvent::CloseRequested { api, .. } = event else { return };
        match advance(held.app_handle(), Guard::requested) {
            Step::Close => {}
            step => {
                api.prevent_close();
                follow(&held, step);
            }
        }
    });
}

/// The page's answer, from the `close_state` command.
pub fn answer<R: Runtime>(window: &WebviewWindow<R>, state: EditState) {
    follow(window, advance(window.app_handle(), |guard| guard.answered(state)));
}

fn follow<R: Runtime>(window: &WebviewWindow<R>, step: Step) {
    match step {
        Step::Stay => {}
        // Not `close`, which would ask again.
        Step::Close => {
            if let Err(e) = window.destroy() {
                eprintln!("sk1ll-gui: closing the window failed: {e}");
            }
        }
        Step::AskPage(request) => {
            let _ = window.app_handle().emit(CLOSE_REQUESTED_EVENT, ());
            let window = window.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(ANSWER_TIMEOUT).await;
                follow(&window, advance(window.app_handle(), |guard| guard.timed_out(request)));
            });
        }
        Step::AskUser(question) => ask(window, question),
    }
}

fn ask<R: Runtime>(window: &WebviewWindow<R>, question: Question) {
    let (title, message, close, stay) = match question {
        Question::Unsaved => {
            ("Close and discard your text?", "What you typed isn't saved yet.", "Discard", "Keep editing")
        }
        Question::Saving => (
            "Close before this finishes?",
            "Changes are still being saved or applied. What hasn't finished could be lost.",
            "Close",
            "Keep open",
        ),
        Question::NotResponding => (
            "Close 0xSk1ll anyway?",
            "The window isn't responding, so any unsaved changes would be lost.",
            "Close",
            "Keep open",
        ),
    };
    let asked = window.clone();
    window
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(close.into(), stay.into()))
        .parent(window)
        .show(move |close| follow(&asked, advance(asked.app_handle(), |guard| guard.decided(close))));
}
