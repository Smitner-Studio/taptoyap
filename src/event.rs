//! The in-process event stream. The core publishes; the pop-up, the tray, the
//! triggers (to release or grab the earbud) and `listen` subscribe.
//!
//! A subscriber gets every event published after it subscribed, in order, on its own channel,
//! and as its first event the current `State` (taken under the same lock as the subscription, so
//! the first frame is consistent). Nothing else is replayed. A subscriber that drops its receiver
//! is forgotten on the next publish. Events are cheap and frequent (level and elapsed arrive per
//! audio chunk); a UI throttles on its side.

use crate::config::Config;
use crate::transcribe::Words;
use std::fmt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where the core is. `Off` is the armed switch: while off, triggers are ignored and the earbud
/// is released (the tap plays music). Idle, Listening and Finishing are the on states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Off,
    Idle,
    Listening,
    /// The yap ended; the engine's reading of it and the tidy-up are running.
    Finishing,
}

impl fmt::Display for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            State::Off => "off",
            State::Idle => "idle",
            State::Listening => "listening",
            State::Finishing => "finishing",
        })
    }
}

/// Where the ended yap's words stand, for the pop-up to say: they wait while another window has
/// focus, then land or go to the clipboard unpasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paste {
    /// They wait for the window the yap began in. Holds that app's name when the desk knows it,
    /// else an empty string.
    Waiting(String),
    /// The wait is over: they landed.
    Landed,
    /// They did not land and are on the clipboard.
    Unpasted,
    /// The same, because the desktop does not let this app type: the sentence says why.
    Refused(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    State(State),
    /// The microphone really delivered sound: the first non-silent chunk of the yap, never the
    /// trigger. The listening click plays on this.
    CaptureStarted,
    /// Input level of the latest chunk, RMS 0.0 to 1.0.
    Level(f32),
    /// Time spoken into the current yap, counted from audio received.
    Elapsed(Duration),
    /// The phrase judge heard the speaker talking in the latest chunk; sent for each such chunk,
    /// whether or not the engine shows words (a server engine shows none until the end).
    Talking,
    /// The preview: `sure` is a finished phrase, `tentative` the guess for what is being said.
    /// Nothing here is typed; the yap's final text is read once at its end.
    Words(Words),
    /// A problem a person should know about, in its exact words; the core keeps running.
    Error(String),
    /// A yap did not start, was stopped by something else than its person, or could not all be read: the
    /// one plain sentence for that (`Error::plain`). An `Error` with the exact words went before it.
    Failed(String),
    /// A yap is over in which nothing was said, as far as could be heard, whatever ended it but `Off`, with the
    /// sentence for it. Nothing has failed: what has is told as `Failed`, and this does not follow it; a yap of
    /// two seconds or more in which no sound came at all is `Failed` too.
    Unheard(&'static str),
    /// What became of the ended yap's words (see `Paste`). Never carries the words.
    Paste(Paste),
    /// A reload applied this config (the settings window and the tray redraw from it).
    Config(Arc<Config>),
    /// The settings panel was asked for: by the tray, which also closes it (`toggle`), or by
    /// `taptoyap open`, which only shows it.
    Settings {
        toggle: bool,
    },
}

#[derive(Default)]
struct Inner {
    subscribers: Vec<Sender<Event>>,
    last_state: Option<State>,
}

#[derive(Clone, Default)]
pub struct Bus {
    inner: Arc<Mutex<Inner>>,
}

impl Bus {
    pub fn new() -> Bus {
        Bus::default()
    }

    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = channel();
        let mut inner = self.inner.lock().unwrap();
        if let Some(state) = inner.last_state {
            let _ = tx.send(Event::State(state));
        }
        inner.subscribers.push(tx);
        rx
    }

    pub fn publish(&self, event: Event) {
        let mut inner = self.inner.lock().unwrap();
        if let Event::State(s) = &event {
            inner.last_state = Some(*s);
        }
        inner.subscribers.retain(|s| s.send(event.clone()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribers_each_get_events_and_dead_ones_are_dropped() {
        let bus = Bus::new();
        let a = bus.subscribe();
        let b = bus.subscribe();
        drop(b);
        bus.publish(Event::State(State::Listening));
        assert_eq!(a.recv().unwrap(), Event::State(State::Listening));
        assert_eq!(bus.inner.lock().unwrap().subscribers.len(), 1);
    }

    #[test]
    fn a_late_subscriber_first_gets_the_current_state() {
        let bus = Bus::new();
        bus.publish(Event::State(State::Idle));
        bus.publish(Event::State(State::Listening));
        bus.publish(Event::Level(0.5));
        let late = bus.subscribe();
        assert_eq!(late.recv().unwrap(), Event::State(State::Listening));
        assert!(late.try_recv().is_err());
    }
}
