//! The pop-up, the tray, the settings window and the three quiet clicks (`sounds`). They touch
//! the core only through the event stream (what to draw) and `Handle` (a tray click calls `post`:
//! a click never blocks the UI thread, the outcome arrives on the event stream).
//!
//! One process: GPUI owns the main thread, ksni runs the tray on its own thread, and the two
//! share nothing but a channel: the tray's Quit item sends on it, and the GPUI thread answers by
//! leaving. Settings is a control command: the core answers it with `Event::Settings`, which the
//! GPUI thread answers by opening the panel (or, from the tray, closing it).

mod card;
pub(crate) mod feel;
mod full;
mod lemon;
mod line;
pub mod mark;
#[cfg(target_os = "linux")]
mod pointer;
mod popup;
mod settings;
mod slide;
pub mod sounds;
#[cfg(target_os = "linux")]
mod tray;

use crate::config::Config;
use crate::core::Handle;
use crate::event::Event;
#[cfg(target_os = "macos")]
use crate::macos::pointer;
#[cfg(target_os = "linux")]
use gpui::{WindowKind, layer_shell::LayerShellOptions};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// What wakes the pop-up's thread: the core's events and the tray's Quit.
pub enum Wake {
    Event(Event),
    Quit,
}

/// Whether the person asked for less motion. Linux has no one place to ask, so there nobody has.
fn calm() -> bool {
    #[cfg(target_os = "macos")]
    return crate::macos::calm();
    #[cfg(not(target_os = "macos"))]
    false
}

/// Called once at start of `taptoyap run`, after the control socket serves. Blocks the main
/// thread until a `Wake::Quit` comes through `inbox` (the tray's Quit, or the caller's signal
/// watcher, which holds a `Sender` of it). With no Wayland display there is nothing to draw: say
/// so and wait for the Quit, so the core still serves the socket. The two event streams are
/// subscribed by the caller before the socket serves, so no reload misses them.
pub fn start(
    cfg: &Config,
    handle: &Handle,
    wake: Sender<Wake>,
    inbox: Receiver<Wake>,
    tray_events: Receiver<Event>,
    popup_events: Receiver<Event>,
) {
    #[cfg(target_os = "macos")]
    crate::macos::menu_bar::start(handle.clone(), tray_events, cfg.ui.tray);
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("taptoyap: no Wayland display, running without the pop-up and the tray");
        // Nothing reads the events here, and unread they would queue for good.
        drop((tray_events, popup_events));
        while !matches!(inbox.recv(), Ok(Wake::Quit) | Err(_)) {}
        return;
    }
    #[cfg(target_os = "linux")]
    tray::start(handle.clone(), tray_events, wake.clone(), cfg.ui.tray);
    // One inbox for everything that wakes the pop-up, so its thread can block on it.
    std::thread::spawn(move || {
        for event in popup_events {
            if wake.send(Wake::Event(event)).is_err() {
                break;
            }
        }
    });
    popup::run(inbox, Arc::new(cfg.clone()), handle.clone());
}

/// Whether the pop-up floats over everything and never takes the keyboard: everywhere but on a
/// Wayland compositor without layer-shell (GNOME).
fn overlay() -> bool {
    #[cfg(target_os = "linux")]
    return crate::wl::globals().layer_shell;
    #[cfg(target_os = "macos")]
    true
}

/// A layer surface where the compositor has layer-shell, an ordinary window where it has none
/// (GNOME), which sits where the compositor puts it and floats over nothing.
#[cfg(target_os = "linux")]
fn kind(layer: LayerShellOptions) -> WindowKind {
    pick(overlay(), layer)
}

#[cfg(target_os = "linux")]
fn pick(layer_shell: bool, layer: LayerShellOptions) -> WindowKind {
    if layer_shell {
        WindowKind::LayerShell(layer)
    } else {
        WindowKind::Normal
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_without_layer_shell_gets_an_ordinary_window() {
        let layer = LayerShellOptions::default;
        assert!(matches!(pick(false, layer()), WindowKind::Normal));
        assert!(matches!(pick(true, layer()), WindowKind::LayerShell(_)));
    }
}
