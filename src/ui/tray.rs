//! The tray: one icon that is struck through while Off, red while yapping, plain while idle. A left click
//! switches On/Off (so a tap of the earbud can play music again); the right-click menu starts or
//! stops a yap, opens the settings window and quits.

use super::Wake;
use super::mark::{self, Mark};
use crate::control::Command;
use crate::core::Handle;
use crate::event::{Event, State};
use ksni::blocking::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};
use std::sync::mpsc::{Receiver, Sender};

struct Tray {
    state: State,
    handle: Handle,
    ui: Sender<Wake>,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "taptoyap".into()
    }

    fn title(&self) -> String {
        match self.state {
            State::Off => "Tap to Yap (off)",
            State::Listening => "Tap to Yap (yapping)",
            _ => "Tap to Yap",
        }
        .into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![icon(self.state)]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let cmd = if self.state == State::Off {
            Command::On
        } else {
            Command::Off
        };
        self.handle.post(cmd);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let yapping = self.state == State::Listening;
        vec![
            StandardItem {
                label: if yapping {
                    "Stop yapping"
                } else {
                    "Start yapping"
                }
                .into(),
                enabled: self.state != State::Off,
                activate: Box::new(|t: &mut Self| t.handle.post(Command::Toggle)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings".into(),
                activate: Box::new(|t: &mut Self| t.handle.post(Command::SettingsToggle)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                // Off ends a yap in progress; the pop-up waits for it to be handed over, and the process for it to be typed, before it quits.
                activate: Box::new(|t: &mut Self| {
                    t.handle.post(Command::Off);
                    let _ = t.ui.send(Wake::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Show the tray and keep its icon on the core's state; `ui.tray` shows or hides it again on each
/// `Event::Config`. A desktop with no tray host is not an error: the app runs without the icon.
pub fn start(handle: Handle, events: Receiver<Event>, ui: Sender<Wake>, shown: bool) {
    std::thread::spawn(move || {
        let show = |state| {
            let tray = Tray {
                state,
                handle: handle.clone(),
                ui: ui.clone(),
            };
            tray.spawn()
                .inspect_err(|e| eprintln!("taptoyap: no tray ({e}); running without the icon"))
                .ok()
        };
        let mut state = State::Idle;
        let mut tray = if shown { show(state) } else { None };
        for event in events {
            match event {
                Event::State(s) => {
                    state = s;
                    if tray
                        .as_ref()
                        .is_some_and(|t| t.update(|t| t.state = s).is_none())
                    {
                        tray = None;
                    }
                }
                Event::Config(c) => match (c.ui.tray, tray.take()) {
                    (true, None) => tray = show(state),
                    (false, Some(t)) => {
                        t.shutdown().wait();
                    }
                    (_, t) => tray = t,
                },
                _ => {}
            }
        }
    });
}

/// The lemon, 32x32, ARGB32 as the StatusNotifierItem spec wants it. Its mouth stays at one step
/// while yapping: each change would be a D-Bus round trip to the bar.
fn icon(state: State) -> ksni::Icon {
    const N: usize = 32;
    let (mark, [r, g, b], dim) = match state {
        State::Off => (Mark::Off, [0x90; 3], 0.6),
        State::Listening => (Mark::Yapping(2), [0xe5, 0x48, 0x4d], 1.0),
        _ => (Mark::Idle, [0xee; 3], 1.0),
    };
    // Clear pixels carry no colour: a host that reads the pixmap as premultiplied (swaybar does)
    // would draw them as bright blocks.
    let data = mark::alpha(mark, N)
        .into_iter()
        .map(|a| (a as f32 * dim) as u8)
        .flat_map(|a| if a == 0 { [0; 4] } else { [a, r, g, b] })
        .collect();
    ksni::Icon {
        width: N as i32,
        height: N as i32,
        data,
    }
}
