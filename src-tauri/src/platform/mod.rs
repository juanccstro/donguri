//! OS integration that Tauri does not cover: showing windows without
//! activating them, foreground/fullscreen detection and display changes.

#[cfg(windows)]
pub mod clipwatch;
#[cfg(windows)]
pub mod mouse;
#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::{
    chromium_at, exe_at, focus_last_app, focus_process, focus_window, idle_ms, install, ours_at, set_rect, set_visible,
    window_owner,
};

#[cfg(not(windows))]
mod fallback {
    use tauri::{AppHandle, WebviewWindow};

    // TODO(macOS): NSWorkspace didActivateApplication for the blacklist and
    // fullscreen detection; NSApplicationDidChangeScreenParameters for displays.
    pub fn install(_app: &AppHandle, _squirrel: &WebviewWindow) {}

    /// TODO(macOS): remember the frontmost app and re-activate it.
    pub fn focus_last_app() -> bool {
        false
    }

    pub fn focus_window(win: &WebviewWindow) {
        let _ = win.set_focus();
    }

    /// TODO(macOS): NSRunningApplication for the agents' windows.
    pub fn window_owner(_parents: &[u32]) -> Option<(u32, String)> {
        None
    }

    pub fn focus_process(_pid: u32) {}

    /// TODO(macOS): CGEventSourceSecondsSinceLastEventType.
    pub fn idle_ms() -> u64 {
        0
    }

    pub fn set_rect(win: &WebviewWindow, x: i32, y: i32, w: u32, h: u32) {
        let _ = win.set_size(tauri::PhysicalSize::new(w, h));
        let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
    }

    pub fn set_visible(win: &WebviewWindow, visible: bool) {
        let _ = if visible { win.show() } else { win.hide() };
    }
}
#[cfg(not(windows))]
pub use fallback::{focus_last_app, focus_process, focus_window, idle_ms, install, set_rect, set_visible, window_owner};
