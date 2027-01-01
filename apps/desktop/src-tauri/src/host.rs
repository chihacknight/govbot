//! What a command runs inside: the desktop window (`Host::App`) or the headless web server
//! (`Host::Headless`, `govbot-desktop --serve --headless`, no window and no GTK main loop, the
//! shape a container needs). Commands that report progress take a `Host` instead of Tauri's
//! `AppHandle`, so the same functions serve the window and the browser (web.rs).
//!
//! Events go to the window (Tauri's `emit`) and to every browser listening on the web view's
//! event stream (`web::broadcast`), so a download started from either shows its progress in both.

use serde::Serialize;
use std::sync::OnceLock;
use tauri::ipc::{CommandArg, CommandItem, InvokeError};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Clone)]
pub enum Host {
    App(AppHandle),
    Headless,
}

/// The app's version when there is no Tauri app to ask (headless): from the same
/// `tauri.conf.json` context, set once at startup.
static HEADLESS_VERSION: OnceLock<String> = OnceLock::new();

pub fn set_headless_version(v: String) {
    let _ = HEADLESS_VERSION.set(v);
}

impl Host {
    /// Send an event to the window (if there is one) and to the web view's listeners.
    pub fn emit<S: Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), ()> {
        crate::web::broadcast(event, &payload);
        match self {
            Host::App(app) => app.emit(event, payload).map_err(|_| ()),
            Host::Headless => Ok(()),
        }
    }

    pub fn version(&self) -> String {
        match self {
            Host::App(app) => app.package_info().version.to_string(),
            Host::Headless => HEADLESS_VERSION.get().cloned().unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string()),
        }
    }
}

/// Lets a `#[tauri::command]` take a `Host` the way it would take an `AppHandle`.
impl<'de> CommandArg<'de, tauri::Wry> for Host {
    fn from_command(command: CommandItem<'de, tauri::Wry>) -> Result<Self, InvokeError> {
        Ok(Host::App(command.message.webview().app_handle().clone()))
    }
}
