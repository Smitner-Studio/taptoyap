//! The pop-up: a dark card at the bottom centre with a grey meter, the timer and one line of the
//! newest words, in one of two styles: the Super minimal capsule, or the Full card with a figure
//! (`full.rs`) that stands by in the dark and lights up while words arrive. A layer-shell
//! overlay that never takes focus and lets every click through. It obeys the motion rules: a
//! 150 ms fade, no slide, no flash, fixed-width timer digits, a voice wave that scrolls off slowly, one
//! size in every state. This file is the window and its fade; the card it shows is `card.rs`, which
//! the settings panel's stage draws as well.

use super::Wake;
use super::card::{self, Card};
use super::full;
use super::pointer::Pointer;
use super::settings;
use crate::config::{Config, PopupStyle};
use crate::core::Handle;
use crate::event::{Event, Paste, State};
use crate::persona::Persona;
use gpui::{
    AnyWindowHandle, App, Bounds, Context, QuitMode, Size, Window, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, layer_shell::*, point, prelude::*, px,
};
use gpui_platform::application;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub(super) const FADE: f32 = 0.150;
pub(super) const FRAME: Duration = Duration::from_millis(33);
/// How often the pointer is asked for while the Full card shows: ten times a second. The head's
/// spring carries it smoothly between answers, at frame rate.
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// How long the pop-up stays to say the words were not pasted.
const UNPASTED_SHOWN: Duration = Duration::from_secs(4);
/// The gap between the pop-up and the bottom of the screen; the pointer is judged from its centre.
pub(super) const BOTTOM_MARGIN: f32 = 48.0;

/// What the loop does after a tick.
enum Next {
    /// Tick again after this long: something moves.
    After(Duration),
    /// Nothing moves: sleep until the next message.
    Wake,
    Quit,
}

struct Popup {
    /// The tray's Quit came; the app leaves once the yap has been handed over.
    quitting: bool,
    /// The config the core runs now, which the settings window starts from.
    config: Arc<Config>,
    handle: Handle,
    settings: settings::Slot,
    state: State,
    /// What the card shows, which the settings panel's stage draws too.
    card: Card,
    /// How visible the pop-up is, 0.0 to 1.0.
    opacity: f32,
    last: Instant,
    /// The pop-up's window, open only while a yap shows. The compositor places each new one on
    /// the focused monitor, because no output is named (wlr-layer-shell: null output).
    window: Option<Rc<Cell<Option<AnyWindowHandle>>>>,
    /// What the open window draws: fixed for the whole yap, so it never changes size mid-yap.
    look: (PopupStyle, Persona),
    looked: Instant,
    /// The monitor the yap began on, asked for once. Gone while an answer is being fetched.
    pointer: Option<Pointer>,
    /// The ended yap's words wait for their window: the pop-up stays and says so.
    waiting: bool,
    /// The words were not pasted: the pop-up says so until then.
    unpasted_until: Option<Instant>,
}

impl Popup {
    /// The loop runs a tick per frame while something moves and otherwise blocks on `inbox`, so an
    /// idle app wakes for nothing but a message.
    fn new(
        mut inbox: Receiver<Wake>,
        config: Arc<Config>,
        handle: Handle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            let mut wakes = Vec::new();
            loop {
                wakes.extend(inbox.try_iter());
                match this.update(cx, |p, cx| p.tick(std::mem::take(&mut wakes), cx)) {
                    Ok(Next::After(wait)) => cx.background_executor().timer(wait).await,
                    Ok(Next::Wake) => {
                        let (back, message) = cx
                            .background_executor()
                            .spawn(async move {
                                let message = inbox.recv();
                                (inbox, message)
                            })
                            .await;
                        inbox = back;
                        match message {
                            Ok(wake) => wakes.push(wake),
                            // Every sender is gone: nothing can wake the app again.
                            Err(_) => break,
                        }
                    }
                    Ok(Next::Quit) | Err(_) => {
                        cx.update(|cx| cx.quit());
                        break;
                    }
                }
            }
        })
        .detach();
        Popup {
            quitting: false,
            look: (config.ui.popup, config.ui.persona),
            config,
            handle,
            settings: Rc::default(),
            state: State::Idle,
            card: Card::new(cx.svg_renderer()),
            opacity: 0.0,
            last: Instant::now(),
            window: None,
            looked: Instant::now(),
            waiting: false,
            unpasted_until: None,
            pointer: Some(Pointer::default()),
        }
    }

    /// Open the window; with no output named it lands on the monitor that has focus now.
    fn open(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity();
        self.look = (self.config.ui.popup, self.config.ui.persona);
        self.pointer = Some(Pointer::default());
        self.card.figure.warm(self.look.1);
        let (width, height) = card::size(self.look.0);
        let slot = Rc::new(Cell::new(None));
        self.window = Some(slot.clone());
        let opened = cx.open_window(
            WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: Size::new(px(width), px(height)),
                })),
                app_id: Some("taptoyap".to_string()),
                window_background: WindowBackgroundAppearance::Transparent,
                kind: WindowKind::LayerShell(LayerShellOptions {
                    namespace: "taptoyap-popup".to_string(),
                    layer: Layer::Overlay,
                    anchor: Anchor::BOTTOM,
                    margin: Some((px(0.), px(0.), px(BOTTOM_MARGIN), px(0.))),
                    keyboard_interactivity: KeyboardInteractivity::None,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, _| {
                // An empty input region: every click falls through to the window below.
                window.set_input_region(Some(&[]));
                slot.set(Some(window.window_handle()));
                this
            },
        );
        opened.detach_and_log_err(cx);
    }

    /// Ask where the pointer is and turn the figure toward it. The socket round trips run off the
    /// UI thread; a read still out when the next is due is not asked twice.
    fn look_at_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(mut pointer) = self.pointer.take() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let (pointer, offset) = cx
                .background_executor()
                .spawn(async move {
                    let offset = pointer.offset();
                    (pointer, offset)
                })
                .await;
            let _ = this.update(cx, |p, _| {
                // A yap that began meanwhile keeps its own fresh pointer.
                if p.pointer.is_none() {
                    p.pointer = Some(pointer);
                }
                let (dx, dy) = offset.unwrap_or_default();
                p.card.figure.look(full::facing(dx), full::facing_y(dy));
            });
        })
        .detach();
    }

    fn shown(&self) -> bool {
        matches!(self.state, State::Listening | State::Finishing)
            || self.waiting
            || self.unpasted_until.is_some()
    }

    /// Say how the ended yap's words stand. A yap that is listening again has the card, so the
    /// last one's news is left to the sound and the journal.
    fn paste(&mut self, paste: Paste, now: Instant) -> bool {
        if self.state == State::Listening {
            return false;
        }
        match paste {
            Paste::Waiting(app) => {
                self.waiting = true;
                self.card.notice(Some(waiting(&app)), false)
            }
            Paste::Landed => {
                self.waiting = false;
                self.card.notice(None, false)
            }
            Paste::Unpasted => {
                self.waiting = false;
                self.unpasted_until = Some(now + UNPASTED_SHOWN);
                self.card.notice(Some(UNPASTED.into()), true)
            }
        }
    }

    /// Take what was said, move the fade and the meter on, redraw when something moves.
    fn tick(&mut self, wakes: Vec<Wake>, cx: &mut Context<Self>) -> Next {
        let now = Instant::now();
        let dt = card::frame_dt(&mut self.last, now);
        let opacity_before = self.opacity;
        let mut dirty = false;
        for wake in wakes {
            let event = match wake {
                Wake::Event(event) => event,
                Wake::Quit => {
                    self.quitting = true;
                    continue;
                }
            };
            match event {
                Event::State(s) => {
                    if s == State::Listening && self.state != State::Listening {
                        self.card.reset();
                        self.waiting = false;
                        self.unpasted_until = None;
                        dirty = true;
                    }
                    if s != State::Listening {
                        dirty |= self.card.settle();
                    }
                    self.state = s;
                    settings::watched(&self.settings, &event, now, cx);
                }
                Event::Config(c) => {
                    settings::reloaded(&self.settings, &c, cx);
                    self.config = c;
                }
                Event::Level(_) | Event::Talking | Event::Elapsed(_) | Event::Words(_) => {
                    dirty |= self.card.event(&event, now);
                    settings::watched(&self.settings, &event, now, cx);
                }
                Event::Settings { toggle } => settings::open(
                    &self.settings,
                    &self.config,
                    &self.handle,
                    self.state,
                    toggle,
                    cx,
                ),
                Event::Paste(p) => dirty |= self.paste(p, now),
                Event::CaptureStarted | Event::Error(_) => {}
            }
        }
        if self.unpasted_until.is_some_and(|t| now >= t) {
            self.unpasted_until = None;
            dirty |= self.card.notice(None, false);
        }
        // Leaving only once the yap has been handed over lets the words arrive: the core ends a yap within a bound of its own, so there is no timer here.
        if self.quitting && !self.shown() {
            return Next::Quit;
        }
        let target = if self.shown() { 1.0 } else { 0.0 };
        let step = dt / FADE;
        self.opacity = if self.opacity < target {
            (self.opacity + step).min(target)
        } else {
            (self.opacity - step).max(target)
        };
        // Redraw only what the eye can see change: the fade, a meter bar, the timer, the words.
        if self.shown() && self.window.is_none() {
            self.open(cx);
        } else if !self.shown() && self.opacity == 0.0 {
            // Not yet created (the slot is empty) means wait one more tick.
            if let Some(w) = self.window.as_ref().and_then(|s| s.get()) {
                self.window = None;
                cx.update_window(w, |_, window, _| window.remove_window())
                    .ok();
            }
        }
        let full = self.shown() && self.look.0 == PopupStyle::Full;
        if full && now.duration_since(self.looked) >= LOOK_EVERY {
            self.looked = now;
            self.look_at_pointer(cx);
        }
        dirty |= self.card.tick(now, dt, full);
        if dirty || self.opacity != opacity_before {
            cx.notify();
        }
        if moves(self.opacity, self.shown(), self.window.is_some()) {
            Next::After(FRAME)
        } else {
            Next::Wake
        }
    }
}

const UNPASTED: &str = "Went nowhere! Paste it from your clipboard.";

/// What the pop-up says while the words wait for the window the yap began in.
fn waiting(app: &str) -> String {
    match app {
        "" => "Waiting for your app: go back to it".into(),
        app => format!("Waiting for {app}: go back to it"),
    }
}

/// Does anything still change on its own: a yap shows, the card fades, or a window waits to be
/// closed once it has faded. When not, the app sleeps until a message arrives.
fn moves(opacity: f32, shown: bool, window_open: bool) -> bool {
    opacity > 0.0 || shown || window_open
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.card
            .render(self.look.0, self.look.1, self.opacity, window)
    }
}

/// Run the GPUI app on this thread until the tray's Quit.
pub fn run(inbox: Receiver<Wake>, config: Arc<Config>, handle: Handle) {
    // No window is open between yaps, so only the tray's Quit may end the app.
    application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            // The model outlives every window: it opens one when a yap starts, closes it after the fade.
            let popup = cx.new(|cx| Popup::new(inbox, config, handle, cx));
            std::mem::forget(popup);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_names_the_app_when_it_is_known_and_the_failure_says_where_the_words_are() {
        assert_eq!(waiting("firefox"), "Waiting for firefox: go back to it");
        assert_eq!(waiting(""), "Waiting for your app: go back to it");
        assert_eq!(UNPASTED, "Went nowhere! Paste it from your clipboard.");
    }

    #[test]
    fn nothing_asks_for_a_frame_while_idle() {
        assert!(!moves(0.0, false, false), "idle: the loop blocks");
        assert!(moves(0.0, true, false), "a yap begins");
        assert!(moves(0.4, false, true), "fading out");
        assert!(moves(0.0, false, true), "the window is still to close");
    }
}
