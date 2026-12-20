//! The pop-up, the tray, the settings window and the three quiet clicks (`sounds`). They touch
//! the core only through the event stream (what to draw) and `Handle` (a tray click calls `post`:
//! a click never blocks the UI thread, the outcome arrives on the event stream).
//!
//! One process: GPUI owns the main thread, ksni runs the tray on its own thread, and the two
//! share nothing but a channel: the tray's Quit item sends on it, and the GPUI thread answers by
//! leaving. Settings is a control command: the core answers it with `Event::Settings`, which the
//! GPUI thread answers by opening the panel (or, from the tray, closing it).

mod card;
mod full;
mod line;
mod pointer;
mod popup;
mod settings;
pub mod sounds;
mod tray;

use crate::config::Config;
use crate::core::Handle;
use crate::event::Event;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// What wakes the pop-up's thread: the core's events and the tray's Quit.
pub enum Wake {
    Event(Event),
    Quit,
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
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("taptoyap: no Wayland display, running without the pop-up and the tray");
        // Nothing reads the events here, and unread they would queue for good.
        drop((tray_events, popup_events));
        while !matches!(inbox.recv(), Ok(Wake::Quit) | Err(_)) {}
        return;
    }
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
