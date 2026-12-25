//! The pop-up: a dark card at the bottom centre with a yellow meter, the timer and one line of the
//! newest words, in one of two styles: the Super minimal capsule, or the Full card with a figure
//! (`full.rs`) that sleeps in the dark and wakes when somebody speaks. A layer-shell
//! overlay that never takes focus and lets every click through. It obeys the motion rules: a
//! 150 ms fade, no slide, no flash, fixed-width timer digits, bars that spring with the voice, one
//! size in every state. This file is the window and its fade; the card it shows is `card.rs`, which
//! the settings panel's stage draws as well.

use super::Wake;
use super::card::{self, Card};
use super::feel;
use super::full;
use super::pointer::Pointer;
use super::settings;
use crate::config::{Config, PopupStyle};
use crate::core::Handle;
use crate::event::{Event, Paste, State};
#[cfg(target_os = "macos")]
use gpui::WindowKind;
#[cfg(target_os = "linux")]
use gpui::layer_shell::*;
use gpui::{AnyWindowHandle, App, Context, QuitMode, Window, prelude::*};
use gpui::{Bounds, Size, WindowBackgroundAppearance, WindowBounds, WindowOptions, point, px};
use gpui_platform::application;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

pub(super) const FADE: f32 = 0.150;
pub(in crate::ui) const FRAME: Duration = Duration::from_millis(33);
/// How often the pointer is asked for while the Full card shows: ten times a second. The head's
/// spring carries it smoothly between answers, at frame rate.
const LOOK_EVERY: Duration = Duration::from_millis(100);
/// How long the pop-up stays to say the words were not pasted.
const UNPASTED_SHOWN: Duration = Duration::from_secs(4);
/// How long it says that it heard nothing.
const UNHEARD_SHOWN: Duration = Duration::from_secs(2);
/// How long the card outlasts a yap whose words are being pasted: a beat more than the paste
/// waits for the trigger's key to be up.
const PASTING: Duration = Duration::from_millis(350);
/// The gap between the pop-up and the bottom of the screen; the pointer is judged from its centre.
#[cfg(target_os = "linux")]
pub(super) const BOTTOM_MARGIN: f32 = 48.0;
/// The same on macOS, from the Dock.
#[cfg(target_os = "macos")]
const MAC_MARGIN: f32 = 16.0;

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
    look: PopupStyle,
    looked: Instant,
    /// The monitor the yap began on, asked for once. Gone while an answer is being fetched.
    pointer: Option<Pointer>,
    /// The ended yap's words wait for their window: the pop-up stays and says so.
    waiting: bool,
    /// The words were not pasted: the pop-up says so until then.
    unpasted_until: Option<Instant>,
    /// Until when the card says that it heard nothing.
    unheard_until: Option<Instant>,
    /// The yap is over and its paste is on its way: the card stays until then, so a paste that
    /// fails does not make it leave and come back (macOS).
    pasting_until: Option<Instant>,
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
            look: config.ui.popup,
            config,
            handle,
            settings: Rc::default(),
            state: State::Idle,
            card: Card::new(),
            opacity: 0.0,
            last: Instant::now(),
            window: None,
            looked: Instant::now(),
            waiting: false,
            unpasted_until: None,
            unheard_until: None,
            pasting_until: None,
            pointer: Some(Pointer::default()),
        }
    }

    /// Open the window; with no output named it lands on the monitor that has focus now.
    #[cfg(target_os = "linux")]
    fn open(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity();
        self.look = self.config.ui.popup;
        self.pointer = Some(Pointer::default());
        self.card.figure.draw();
        let (width, height) = card::size(self.look);
        let slot = Rc::new(Cell::new(None));
        self.window = Some(slot.clone());
        if !super::overlay() {
            crate::wl::POPUP_HAS_KEYBOARD.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let opened = cx.open_window(
            WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: Size::new(px(width), px(height)),
                })),
                app_id: Some("taptoyap".to_string()),
                window_background: WindowBackgroundAppearance::Transparent,
                kind: super::kind(LayerShellOptions {
                    namespace: "taptoyap-popup".to_string(),
                    layer: Layer::Overlay,
                    anchor: Anchor::BOTTOM,
                    margin: Some((px(0.), px(0.), px(BOTTOM_MARGIN), px(0.))),
                    keyboard_interactivity: KeyboardInteractivity::None,
                    ..Default::default()
                }),
                // An ordinary window asks for focus unless told not to; the words go to the
                // window the person is in, not to this one.
                focus: false,
                is_resizable: false,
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

    /// Open the window: a panel that never becomes the active window and lets every click through,
    /// over every space and full-screen app, on the display with the active window, above the Dock.
    #[cfg(target_os = "macos")]
    fn open(&mut self, cx: &mut Context<Self>) {
        let this = cx.entity();
        self.look = self.config.ui.popup;
        self.card.figure.draw();
        let (width, height) = card::size(self.look);
        let active = super::pointer::active_display().map(|id| gpui::DisplayId::new(id.into()));
        let display = cx
            .displays()
            .into_iter()
            .find(|d| Some(d.id()) == active)
            .or_else(|| cx.primary_display());
        let Some(display) = display else { return };
        let room = display.visible_bounds();
        let origin = point(
            room.center().x - px(width / 2.),
            room.bottom() - px(MAC_MARGIN + height),
        );
        self.pointer = Some(Pointer::on(
            u64::from(display.id()) as u32,
            origin.x.as_f32() + width / 2.,
            origin.y.as_f32() + height / 2.,
        ));
        let slot = Rc::new(Cell::new(None));
        self.window = Some(slot.clone());
        let opened = cx.open_window(
            WindowOptions {
                titlebar: None,
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin,
                    size: Size::new(px(width), px(height)),
                })),
                window_background: WindowBackgroundAppearance::Transparent,
                display_id: Some(display.id()),
                kind: WindowKind::PopUp,
                focus: false,
                is_movable: false,
                is_resizable: false,
                ..Default::default()
            },
            move |window, _| {
                crate::macos::click_through(window);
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

    /// Close the window. One not yet created (the slot is empty) waits for the next tick.
    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.window.as_ref().and_then(|s| s.get()) {
            self.window = None;
            cx.update_window(w, |_, window, _| window.remove_window())
                .ok();
            #[cfg(target_os = "linux")]
            crate::wl::POPUP_HAS_KEYBOARD.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }

    fn shown(&self) -> bool {
        yapping(self.state, super::overlay())
            || self.waiting
            || self.unpasted_until.is_some()
            || self.unheard_until.is_some()
            || self.pasting_until.is_some()
    }

    /// Say how the ended yap's words stand. A yap that is listening again has the card, so the
    /// last one's news is left to the sound and the journal.
    fn paste(&mut self, paste: Paste, now: Instant) -> bool {
        #[cfg(target_os = "linux")]
        if let Paste::Unpasted(say) = &paste
            && !super::overlay()
        {
            // The pop-up would take the keyboard just when the person presses Ctrl+V.
            self.waiting = false;
            crate::notify::tell(say);
            return false;
        }
        if self.state == State::Listening {
            return false;
        }
        match paste {
            Paste::Waiting(app) => {
                self.waiting = true;
                self.unpasted_until = None;
                wait_for(&mut self.card, &app)
            }
            Paste::Landed => {
                self.waiting = false;
                // A card that leaves fades as it is: the meter does not come back for it.
                self.shown() && self.card.notice(None)
            }
            Paste::Unpasted(say) => {
                self.waiting = false;
                self.unpasted_until = Some(now + UNPASTED_SHOWN);
                self.card.notice(None);
                self.card.failure(Some(say))
            }
        }
    }

    /// Take what was said, move the fade and the card on, redraw when something moves.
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
                        self.unheard_until = None;
                        dirty = true;
                    }
                    if s != State::Listening {
                        dirty |= self.card.settle();
                    }
                    if let Some(sent) = sent_to(&self.config, s) {
                        dirty |= self.card.notice(Some(sent));
                    }
                    let ended = self.state == State::Finishing && s == State::Idle;
                    if cfg!(target_os = "macos") && ended {
                        self.pasting_until = Some(now + PASTING);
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
                Event::Failed(ref say) => {
                    // "Hear me" says it beside its own button.
                    if settings::hearing(&self.settings, cx) {
                        settings::watched(&self.settings, &event, now, cx);
                    } else if !super::overlay() {
                        #[cfg(target_os = "linux")]
                        crate::notify::tell(say);
                    } else {
                        // Nothing of the yap before is under it when none began.
                        if !self.shown() {
                            self.card.reset();
                        }
                        self.unpasted_until = Some(now + UNPASTED_SHOWN);
                        dirty |= self.card.failure(Some(say.clone()));
                    }
                }
                Event::Unheard(say) => {
                    if super::overlay() {
                        if !self.shown() {
                            self.card.reset();
                        }
                        self.unheard_until = Some(now + UNHEARD_SHOWN);
                        dirty |= self.card.notice(Some(say.into()));
                    } else {
                        #[cfg(target_os = "linux")]
                        crate::notify::tell(say);
                    }
                }
                Event::Error(_) | Event::CaptureStarted => {}
            }
        }
        if self.unpasted_until.is_some_and(|t| now >= t) {
            self.unpasted_until = None;
            // A card that leaves fades in red. What shows it again clears it: a new yap, a wait, another failure.
            if self.shown() {
                dirty |= self.card.failure(None);
            }
        }
        if self.unheard_until.is_some_and(|t| now >= t) {
            self.unheard_until = None;
            // The yap before may still wait for its window, and then says that here.
            if !self.waiting && self.shown() {
                dirty |= self.card.notice(None);
            }
        }
        if self.pasting_until.is_some_and(|t| now >= t) {
            self.pasting_until = None;
        }
        // Leaving only once the yap has been handed over lets the words arrive: the core ends a yap within a bound of its own, so there is no timer here.
        // While it is read an ordinary window (GNOME) shows no more.
        if self.quitting && self.state != State::Finishing && !self.shown() {
            if !super::overlay() {
                self.close(cx);
            }
            return Next::Quit;
        }
        let target = if self.shown() { 1.0 } else { 0.0 };
        let step = dt / FADE;
        self.opacity = if self.opacity < target {
            (self.opacity + step).min(target)
        } else {
            (self.opacity - step).max(target)
        };
        if !super::overlay() && !self.shown() {
            // The words wait until this window has given the keyboard back: no fade.
            self.opacity = 0.0;
        }
        // Redraw only what the eye can see change: the fade, a meter bar, the timer, the words.
        if self.shown() && self.window.is_none() {
            self.open(cx);
        } else if !self.shown() && self.opacity == 0.0 {
            self.close(cx);
        }
        let full = self.shown() && self.look == PopupStyle::Full;
        if full && now.duration_since(self.looked) >= LOOK_EVERY {
            self.looked = now;
            self.look_at_pointer(cx);
        }
        dirty |= self.card.tick(now, dt, full);
        for picture in self.card.figure.stale() {
            cx.drop_image(picture, None);
        }
        if dirty || self.opacity != opacity_before {
            cx.notify();
        }
        if moves(self.opacity, self.shown(), self.window.is_some()) {
            let awake = self.card.moves(full);
            Next::After(if awake { feel::FRAME } else { FRAME })
        } else {
            Next::Wake
        }
    }
}

/// What the pop-up says of a server that gets the yap: its voice from the start, when there are no
/// words to show, or its words once it is over, when they go to be tidied.
fn sent_to(cfg: &Config, state: State) -> Option<String> {
    match state {
        State::Listening | State::Finishing if cfg.voice_goes_to().is_some() => {
            cfg.voice_goes_to().map(|h| format!("Voice goes to {h}"))
        }
        State::Finishing => cfg.words_go_to().map(|h| format!("Words go to {h}")),
        _ => None,
    }
}

/// What the pop-up says while the words wait for the window the yap began in: first what to do, so that dots can
/// only cut the name.
fn waiting(app: &str) -> String {
    match app {
        "" => "Go back to your app".into(),
        app => format!("Go back to {app}"),
    }
}

/// Does anything still change on its own: a yap shows, the card fades, or a window waits to be
/// closed once it has faded. When not, the app sleeps until a message arrives.
fn moves(opacity: f32, shown: bool, window_open: bool) -> bool {
    opacity > 0.0 || shown || window_open
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.card.render(self.look, self.opacity, window)
    }
}

/// Run the GPUI app on this thread until the tray's Quit.
pub fn run(inbox: Receiver<Wake>, config: Arc<Config>, handle: Handle) {
    // No window is open between yaps, so only the tray's Quit may end the app.
    let app = application().with_quit_mode(QuitMode::Explicit);
    // No Dock icon and no menu bar of its own: it is in the background until asked for.
    #[cfg(target_os = "macos")]
    let app = app.with_windowing(gpui::WindowingRequest::Headless);
    // Opened again while it runs: the settings, as the launcher does on Linux. With the menu bar
    // item hidden this is the way back to them.
    #[cfg(target_os = "macos")]
    app.on_reopen({
        let handle = handle.clone();
        move |_| handle.post(crate::control::Command::Settings)
    });
    app.run(move |cx: &mut App| {
        // The model outlives every window: it opens one when a yap starts, closes it after the fade.
        let popup = cx.new(|cx| Popup::new(inbox, config, handle, cx));
        std::mem::forget(popup);
    });
}

/// A yap shows the pop-up while it listens and, on an overlay, while it finishes. An ordinary
/// window (no layer-shell) can take the keyboard when it opens, so it goes before the words are
/// typed: the paste key must reach the window the person is in, not this one.
fn yapping(state: State, overlay: bool) -> bool {
    state == State::Listening || (overlay && state == State::Finishing)
}

/// The words wait for their window. That goes before a failure: here the person can do something.
fn wait_for(card: &mut Card, app: &str) -> bool {
    let failed = card.failure(None);
    card.notice(Some(waiting(app))) || failed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::UNHEARD;

    #[test]
    fn where_the_words_go_does_not_cover_why_the_microphone_stopped() {
        let cfg = |engine: &str, tidy: bool| {
            Config::from_toml(&format!(
                "[engine]\nname = \"{engine}\"\n[tidy]\non = {tidy}\n\
                 [endpoint]\nurl = \"http://box.lan:80/v1\"\nmodel = \"m\""
            ))
            .unwrap()
        };
        for cfg in [cfg("endpoint", false), cfg("whisper", true)] {
            let mut card = Card::new();
            // The order of a microphone that breaks: told, and only then is the yap read.
            card.failure(Some("The microphone is silent".into()));
            let sent = sent_to(&cfg, State::Finishing);
            assert!(sent.is_some());
            card.notice(sent);
            assert_eq!(card.says(), Some("The microphone is silent"));
        }
    }

    #[test]
    fn nothing_heard_is_said_quietly_over_where_the_words_would_go_and_under_a_failure() {
        let mut card = Card::new();
        card.notice(Some("Voice goes to box.lan".into()));
        card.notice(Some(UNHEARD.into()));
        assert_eq!(card.says(), Some(UNHEARD));
        assert!(!card.figure.shocked, "nothing has failed");
        card.failure(Some("Can't open the microphone".into()));
        card.notice(Some(UNHEARD.into()));
        assert_eq!(card.says(), Some("Can't open the microphone"));
    }

    #[test]
    fn words_that_wait_for_their_window_go_before_a_failure() {
        let mut card = Card::new();
        card.failure(Some("The microphone is silent".into()));
        assert!(wait_for(&mut card, "firefox"));
        assert_eq!(card.says(), Some("Go back to firefox"));
    }

    #[test]
    fn an_ordinary_window_is_gone_before_the_words_are_typed() {
        assert!(yapping(State::Listening, false));
        assert!(
            !yapping(State::Finishing, false),
            "typing follows: focus must be back"
        );
        assert!(
            yapping(State::Finishing, true),
            "an overlay never takes the keyboard"
        );
        assert!(!yapping(State::Idle, true));
    }

    #[test]
    fn words_that_wait_name_their_app() {
        assert_eq!(waiting("firefox"), "Go back to firefox");
        assert_eq!(waiting(""), "Go back to your app");
    }

    #[test]
    fn a_server_that_gets_the_voice_or_the_words_is_named() {
        let said = |engine: &str, tidy: bool| {
            let cfg = Config::from_toml(&format!(
                "[engine]\nname = \"{engine}\"\n[tidy]\non = {tidy}\n\
                 [endpoint]\nurl = \"http://box.lan:80/v1\"\nmodel = \"m\""
            ))
            .unwrap();
            [State::Listening, State::Finishing, State::Idle]
                .map(|s| sent_to(&cfg, s).unwrap_or_default())
        };
        let voice = "Voice goes to box.lan";
        assert_eq!(said("whisper", false), ["", "", ""]);
        assert_eq!(said("whisper", true), ["", "Words go to box.lan", ""]);
        assert_eq!(said("endpoint", false), [voice, voice, ""]);
        assert_eq!(said("endpoint", true), [voice, voice, ""]);
    }

    #[test]
    fn nothing_asks_for_a_frame_while_idle() {
        assert!(!moves(0.0, false, false), "idle: the loop blocks");
        assert!(moves(0.0, true, false), "a yap begins");
        assert!(moves(0.4, false, true), "fading out");
        assert!(moves(0.0, false, true), "the window is still to close");
    }
}
