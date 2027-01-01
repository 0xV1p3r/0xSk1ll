//! The main window: one per Daemon socket, opened at the size it was closed at.
//!
//! The size is kept here rather than by tauri-plugin-window-state, which doesn't fit it to
//! the monitor and saves the size with client-side decorations on Wayland, so the window
//! would grow at every start.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager, Monitor, Runtime, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const LABEL: &str = "main";

/// Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    /// This size within `area` (a monitor without its panels), but never below `min`.
    pub fn fit(self, min: Size, area: Option<Size>) -> Size {
        let area = area.unwrap_or(self);
        Size { width: self.width.min(area.width).max(min.width), height: self.height.min(area.height).max(min.height) }
    }
}

/// The size the window has when it isn't maximized, and whether it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Placement {
    #[serde(flatten)]
    pub size: Size,
    pub maximized: bool,
}

impl Placement {
    /// `None` without a readable file: the window opens at its default size.
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec(self)?)
    }
}

/// Follows a window's size through its events.
#[derive(Debug, Clone, Copy)]
pub struct Tracker {
    placement: Placement,
    previous: Size,
}

impl Tracker {
    pub fn new(placement: Placement) -> Self {
        Self { placement, previous: placement.size }
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn observe(&mut self, size: Size, maximized: bool) {
        if !maximized {
            if size != self.placement.size {
                self.previous = self.placement.size;
                self.placement.size = size;
            }
        } else if !self.placement.maximized && size == self.placement.size {
            // The new size can arrive before the maximized state: that wasn't a size of its own.
            self.placement.size = self.previous;
        }
        self.placement.maximized = maximized;
    }
}

struct Remembered(Mutex<Tracker>);

fn placement_path<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    Ok(app.path().app_config_dir()?.join("window.json"))
}

/// Opens the configured main window (`"create": false`, so that it never shows at another size first).
pub fn open<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let config = app.config().app.windows.iter().find(|w| w.label == LABEL).ok_or(tauri::Error::WindowNotFound)?;
    let default = Placement {
        size: Size { width: config.width as u32, height: config.height as u32 },
        maximized: config.maximized,
    };
    let min = Size {
        width: config.min_width.unwrap_or_default() as u32,
        height: config.min_height.unwrap_or_default() as u32,
    };
    let mut placement = Placement::load(&placement_path(app)?).unwrap_or(default);
    let area = monitor_area(app);
    // On a small, highly scaled screen the footers of dialogs would otherwise be below its edge.
    let min = Size { height: area.map_or(min.height, |area| min.height.min(area.height)), ..min };
    placement.size = placement.size.fit(min, area);
    let window = WebviewWindowBuilder::from_config(app, config)?
        .min_inner_size(min.width.into(), min.height.into())
        .inner_size(placement.size.width.into(), placement.size.height.into())
        .maximized(placement.maximized)
        .build()?;
    app.manage(Remembered(Mutex::new(Tracker::new(placement))));
    let tracked = window.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Resized(_) | WindowEvent::CloseRequested { .. }) {
            // Not the event's own size, which includes client-side decorations (see `content_size`).
            let _ = observe(&tracked);
        }
    });
    Ok(window)
}

fn observe<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    let maximized = window.is_maximized()?;
    let size = content_size(window)?;
    if window.is_minimized()? || size.width == 0 || size.height == 0 {
        return Ok(());
    }
    let state = window.state::<Remembered>();
    let mut tracker = state.0.lock().unwrap_or_else(|e| e.into_inner());
    tracker.observe(size, maximized);
    Ok(())
}

/// The size `inner_size` of the window builder sets. The window's own `inner_size` isn't that
/// one with client-side decorations (Wayland): it includes the title bar and the shadow.
#[cfg(target_os = "linux")]
fn content_size<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<Size> {
    use gtk::prelude::GtkWindowExt;
    let (width, height) = window.gtk_window()?.size();
    Ok(Size { width: width.max(0) as u32, height: height.max(0) as u32 })
}

#[cfg(not(target_os = "linux"))]
fn content_size<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<Size> {
    let size = window.inner_size()?.to_logical::<u32>(window.scale_factor()?);
    Ok(Size { width: size.width, height: size.height })
}

/// Called as the app exits, also for the restart into an update.
pub fn remember<R: Runtime>(app: &AppHandle<R>) {
    let Some(state) = app.try_state::<Remembered>() else { return };
    let placement = state.0.lock().unwrap_or_else(|e| e.into_inner()).placement();
    let saved = placement_path(app).map_err(|e| e.to_string());
    if let Err(e) = saved.and_then(|path| placement.save(&path).map_err(|e| e.to_string())) {
        eprintln!("sk1ll-gui: the window size could not be saved: {e}");
    }
}

/// The primary monitor's, or without one (Wayland has none) the smallest's, so the window
/// fits wherever it opens.
fn monitor_area<R: Runtime>(app: &AppHandle<R>) -> Option<Size> {
    let area = |monitor: &Monitor| {
        let size = monitor.work_area().size.to_logical::<u32>(monitor.scale_factor());
        Size { width: size.width, height: size.height }
    };
    if let Ok(Some(primary)) = app.primary_monitor() {
        return Some(area(&primary));
    }
    let monitors = app.available_monitors().ok()?;
    monitors.iter().map(area).min_by_key(|size| u64::from(size.width) * u64::from(size.height))
}

const TOKEN_ARGUMENT: &str = "--activation-token=";

/// The arguments to start again with, so that a running app gets the launcher's activation
/// token: Wayland lets a window come to the front only with one, the launcher puts it in the
/// environment of the process it starts, and tauri-plugin-single-instance hands over only the
/// arguments. `None` without a token, or if the arguments have one.
pub fn arguments_with_token(args: &[OsString], token: Option<OsString>) -> Option<Vec<OsString>> {
    let token = token.filter(|token| !token.is_empty())?;
    if args.iter().any(|arg| arg.as_encoded_bytes().starts_with(TOKEN_ARGUMENT.as_bytes())) {
        return None;
    }
    let mut argument = OsString::from(TOKEN_ARGUMENT);
    argument.push(token);
    Some(args.iter().cloned().chain([argument]).collect())
}

/// The activation token among a second launch's arguments.
pub fn activation_token(args: &[String]) -> Option<&str> {
    args.iter().find_map(|arg| arg.strip_prefix(TOKEN_ARGUMENT))
}

/// Replaces this process with itself, started with the launcher's activation token as an
/// argument (see [`arguments_with_token`]). Returns if there is none to pass on. Call it
/// first: GTK takes the token out of the environment.
pub fn pass_on_activation_token() {
    use std::os::unix::process::CommandExt;
    let token = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"].into_iter().find_map(std::env::var_os);
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let (Some(args), Ok(exe)) = (arguments_with_token(&args, token), std::env::current_exe()) {
        let error = std::process::Command::new(exe).args(args).exec();
        eprintln!("sk1ll-gui: the activation token could not be passed on: {error}");
    }
}

/// Brings the running window to the front, for a second launch with `args`.
pub fn focus<R: Runtime>(app: &AppHandle<R>, args: &[String]) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    #[cfg(target_os = "linux")]
    if let Some(token) = activation_token(args).map(str::to_owned) {
        let window = window.clone();
        // GTK uses the token for the window's next activation.
        let _ = app.run_on_main_thread(move || {
            use gtk::prelude::GtkWindowExt;
            if let Ok(window) = window.gtk_window() {
                window.set_startup_id(&token);
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = args;
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// The D-Bus name that finds the running app. One app per Daemon socket, not per login
/// session: the apps of the two dev Machines, or of another `XDG_RUNTIME_DIR`, run side by side.
pub fn instance_id(identifier: &str, socket: &Path) -> String {
    let hash = Sha256::digest(socket.as_os_str().as_encoded_bytes());
    let key: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    // A D-Bus name element can't start with a digit.
    format!("{identifier}.s{key}")
}
