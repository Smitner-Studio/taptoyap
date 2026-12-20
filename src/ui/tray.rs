//! The tray: one icon that is dimmed while Off, red while yapping, plain while idle. A left click
//! switches On/Off (so a tap of the earbud can play music again); the right-click menu starts or
//! stops a yap, opens the settings window and quits.

use super::Wake;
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

/// The icon: a microphone, drawn here so there is no image file and no image crate. 32x32,
/// ARGB32 as the StatusNotifierItem spec wants it.
fn icon(state: State) -> ksni::Icon {
    const N: i32 = 32;
    const SUB: i32 = 4;
    let (r, g, b, alpha) = match state {
        State::Off => (0x90, 0x90, 0x90, 0.45),
        State::Listening => (0xe5, 0x48, 0x4d, 1.0),
        _ => (0xee, 0xee, 0xee, 1.0),
    };
    let mut data = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let mut hit = 0;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let px = x as f32 + (sx as f32 + 0.5) / SUB as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SUB as f32;
                    hit += mic(px, py) as i32;
                }
            }
            let a = (hit as f32 / (SUB * SUB) as f32 * alpha * 255.0) as u8;
            // Clear pixels carry no colour: a host that reads the pixmap as premultiplied
            // (swaybar does) would draw them as bright blocks.
            data.extend_from_slice(&if a == 0 { [0; 4] } else { [a, r, g, b] });
        }
    }
    ksni::Icon {
        width: N,
        height: N,
        data,
    }
}

/// Is the point inside the microphone: a capsule, the cradle under it, a stem and a foot.
fn mic(x: f32, y: f32) -> bool {
    // The capsule: everything within 5 of the segment (16, 9)-(16, 14).
    let cy = y.clamp(9.0, 14.0);
    let capsule = (x - 16.0).hypot(y - cy) <= 5.0;
    // The cradle: a ring, lower half only, round the capsule's lower end.
    let ring = ((x - 16.0).hypot(y - 14.0) - 9.0).abs() <= 1.1 && y >= 14.0;
    let stem = (15.0..=17.0).contains(&x) && (23.0..=27.0).contains(&y);
    let foot = (11.0..=21.0).contains(&x) && (27.0..=29.0).contains(&y);
    capsule || ring || stem || foot
}
