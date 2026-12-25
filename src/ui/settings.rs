//! The settings panel: every setting that matters, in the running process. It is the one writer of
//! `config.toml`: a change edits a copy of the config, `Config::save` validates and writes the
//! whole file, and the core is told to reload. There is no save button; an invalid change shows
//! its error in the panel and leaves the file as it was.
//!
//! It wears the kit's theme (light or dark, whichever the system asks for) and nothing of its
//! own: the look is layout and type. One type scale (title 16, section 12, label 13, helper 11),
//! one 4 px grid, labels and controls on two shared column edges, sections told apart by
//! whitespace and a quiet heading. At the top sits the stage: the pop-up itself, drawn by the
//! same code as the real one (`card.rs`), which Style changes at once, and which moves
//! with the voice while "Hear me" is on.

use super::card::{self, Card};
use super::feel;
use super::pointer;
use super::popup::FRAME;
use crate::Result;
use crate::capture;
use crate::config::{self, Config, PopupStyle, QuietEnd};
use crate::control::Command;
use crate::core::Handle;
use crate::endpoint;
use crate::event::{Event, State};
use crate::transcribe;
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Div, Entity, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Render, SharedString,
    Styled, WeakEntity, Window, WindowBounds, WindowOptions, deferred, div, point, prelude::*, px,
    size,
};
#[cfg(target_os = "linux")]
use gpui::{WindowBackgroundAppearance, layer_shell::*};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Theme};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

/// Write `cfg` over the file, then ask the core to reload it. The write is validated and atomic
/// (`Config::save`); the reload is posted, never waited for, because this runs on the UI thread.
/// The core validates again on reload, which only matters if the file was edited by hand.
pub fn apply(path: &Path, cfg: &Config, handle: &Handle) -> Result<()> {
    cfg.save(path)?;
    handle.post(Command::Reload);
    Ok(())
}

/// What this window has saved that the core has not reported back yet, oldest first. Each
/// `Event::Config` for one of them is an echo; any other is an edit made elsewhere. The window
/// validates before it saves, so the core refuses one of its saves only on a read race or an I/O
/// error; that entry stays, which is harmless: the next outside load clears the queue.
#[derive(Default)]
struct Echoes(VecDeque<Config>);

impl Echoes {
    fn saved(&mut self, cfg: &Config) {
        self.0.push_back(cfg.clone());
    }

    /// The core loaded `loaded` while the window shows `shown`: true when it is an edit made
    /// elsewhere. An echo clears itself and every older one, which the core has passed.
    fn outside(&mut self, loaded: &Config, shown: &Config) -> bool {
        if let Some(i) = self.0.iter().position(|c| c == loaded) {
            self.0.drain(..=i);
            return false;
        }
        if loaded == shown {
            return false;
        }
        self.0.clear();
        true
    }
}

/// The config the window shows, which is what the file holds, and what the last change did.
struct Model {
    cfg: Config,
    path: PathBuf,
    handle: Handle,
    /// Why the last change was not saved; `cfg` and the file still hold the change before it.
    error: Option<String>,
    /// Set when a save cleared that error: the text boxes may still hold the refused text.
    reset: bool,
    echoes: Echoes,
}

impl Model {
    fn edit(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Config)) {
        let mut next = self.cfg.clone();
        change(&mut next);
        if next == self.cfg {
            return;
        }
        match apply(&self.path, &next, &self.handle) {
            Ok(()) => {
                self.echoes.saved(&next);
                self.cfg = next;
                self.reset |= self.error.take().is_some();
            }
            Err(e) => self.error = Some(format!("Not saved: {e}")),
        }
        cx.notify();
    }

    /// Take a config the core loaded; false when it only echoes this window's own saves.
    fn take(&mut self, loaded: &Config, cx: &mut Context<Self>) -> bool {
        if !self.echoes.outside(loaded, &self.cfg) {
            return false;
        }
        self.cfg = loaded.clone();
        self.error = None;
        cx.notify();
        true
    }
}

/// How long the keyboard must stay with the panel before losing it means the reader went
/// elsewhere. Sway hands a layer panel the keyboard when the pop-up closes and takes it back within
/// milliseconds, with nobody having touched anything.
const HELD: Duration = Duration::from_millis(300);

/// Whether the panel has the keyboard, and since when.
#[derive(Default)]
struct Grip(Option<Instant>);

impl Grip {
    fn gained(&mut self, now: Instant) {
        self.0.get_or_insert(now);
    }

    /// The keyboard went: true when the panel had held it long enough that the reader left.
    fn lost(&mut self, now: Instant) -> bool {
        self.0
            .take()
            .is_some_and(|since| now.duration_since(since) >= HELD)
    }
}

/// The open window: its handle, and its view so a reload made elsewhere can reach it.
pub type Slot = Rc<RefCell<Option<(AnyWindowHandle, WeakEntity<SettingsView>)>>>;

// The grid: one unit of 4 px, and every size below is a multiple of it. The panel is two columns
// of `COLUMN` px, each a label edge and a control edge `LABEL` px apart.
const UNIT: f32 = 4.;
const MARGIN: f32 = 6. * UNIT;
const COLUMN: f32 = 80. * UNIT;
const LABEL: f32 = 32. * UNIT;
const ROW: f32 = 8. * UNIT;
const PANEL_W: f32 = 2. * COLUMN + 8. * UNIT + 2. * MARGIN;
const PANEL_H: f32 = 840.;
/// What Cohere adds to it: rows for the language and the ums, and what stands under them.
const COHERE_H: f32 = 40. * UNIT;
/// The stage's backdrop, which the Style control sits beside: the rest of the row.
const STAGE_W: f32 = 102. * UNIT;
const STAGE_H: f32 = 36. * UNIT;
/// The "Hear me" button's width: the same whichever word it shows.
const HEAR_W: f32 = 24. * UNIT;
const SIDE_W: f32 = 2. * COLUMN + 8. * UNIT - STAGE_W - 8. * UNIT;
/// Room kept on the screen for the bar the panel sits above, the gap to the corner and the kit's
/// frame (below).
const BAR_ROOM: f32 = 150.;
/// The least the panel shrinks to, however short the screen: one section and the title.
const MIN_H: f32 = 240.;
/// Its height where the desktop does not tell the screen's: it shows every row and Done, scrolls only the
/// credits, and fits beside a bar on a laptop's 768 px.
const UNTOLD_H: f32 = 680.;
#[cfg(target_os = "linux")]
const GAP: f32 = 12.;
/// The kit pads a client-drawn window by 20 px for a shadow and frames it with 1 px. The padding
/// lies past the size the compositor configures, on every side, so the surface is the panel plus
/// the frame line, and the margin from the corner makes up the padding that overhangs it.
const PAD: f32 = 20.;

/// What the trigger section says under its switches.
const TRIGGERS: &str = if cfg!(target_os = "macos") {
    "Either starts a yap, and one more tap ends it. With the earbud tap on, a tap on a Bluetooth earbud always yaps, also while music plays, and the keyboard's play key does the same. Tested with AirPods Pro; other Bluetooth earbuds should work."
} else {
    "Earbud: one tap starts a yap, the next stops it."
};

/// How a switch's row reads the config and writes it.
type Flag = (fn(&Config) -> bool, fn(&mut Config, bool));

/// The switch for `words::Spelling`.
const NAMES: Flag = (|c| c.typing.fix_names, |c, on| c.typing.fix_names = on);

/// The switch for `engine.leave_out_ums`.
const UMS: Flag = (
    |c| c.engine.leave_out_ums,
    |c, on| c.engine.leave_out_ums = on,
);

/// What stands under it.
const LEFT_OUT: &str =
    "Most words said twice and many a \"you know\" go too, now and then a word you meant.";

/// What the voice section says under the microphone.
const MICROPHONE: &str = if cfg!(target_os = "macos") {
    "The default microphone follows your system. With the earbud tap on it is the Mac's own, not the earbud's: an open earbud microphone makes a tap Apple's mute."
} else {
    "The default microphone follows your system."
};

const DOUBLE_TAP: &str = if cfg!(target_os = "macos") {
    "Double-tap Command"
} else {
    "Double-tap Super"
};

/// Whether that switch can do anything here, and what stands below it: a desktop may keep Super for itself, and
/// elsewhere it must be bound first.
fn own_key() -> (bool, Option<String>) {
    #[cfg(target_os = "linux")]
    return match crate::wl::desktop() {
        Some(desktop) => {
            let how = format!(
                "A key of your own does the same. Give the command taptoyap toggle one, such as \
                 Super+Y, under {}.",
                desktop.shortcuts()
            );
            (false, Some(how))
        }
        None => {
            let how = "Super works once your desktop's config binds it. So does a key of your own, \
                       with the command taptoyap toggle.";
            (true, Some(how.into()))
        }
    };
    #[cfg(target_os = "macos")]
    (true, None)
}

/// Tall enough for every row, or as tall as the screen leaves room for: then the sections scroll inside it.
fn panel_height(cohere: bool, screen: Option<f32>) -> f32 {
    let rows = PANEL_H + if cohere { COHERE_H } else { 0. };
    screen.map_or(UNTOLD_H, |h| rows.min(h - BAR_ROOM).max(MIN_H))
}

/// Open the settings panel. One already open is closed when `toggle` (the tray's Settings item)
/// and left open otherwise (`taptoyap open`).
pub fn open(
    slot: &Slot,
    running: &Arc<Config>,
    handle: &Handle,
    state: State,
    toggle: bool,
    cx: &mut App,
) {
    // The app is in the background there, and its windows open behind the active app's.
    #[cfg(target_os = "macos")]
    cx.activate(true);
    let open = slot.borrow().clone();
    if let Some((window, view)) = open {
        let shown = cx.update_window(window, |_, window, cx| {
            if toggle {
                let _ = view.update(cx, |view, cx| view.close(window, cx));
            } else if cfg!(target_os = "macos") {
                window.activate_window();
            }
        });
        if shown.is_ok() {
            return;
        }
        *slot.borrow_mut() = None;
    }
    // The kit registers its themes and actions: about 10 MB the pop-up never needs.
    static KIT: Once = Once::new();
    KIT.call_once(|| gpui_kit::init(cx));
    let path = match config::path() {
        Ok(p) => p,
        Err(e) => return eprintln!("taptoyap: settings: {e}"),
    };
    let (cfg, handle, slot) = ((**running).clone(), handle.clone(), slot.clone());
    // GPUI knows no display height on Wayland (`primary_display` is `None`), so the compositor is
    // asked; only Hyprland answers.
    let screen = pointer::focused_height().or_else(|| {
        let display = cx.primary_display()?;
        Some(display.bounds().size.height.as_f32())
    });
    let height = panel_height(transcribe::can_leave_out_ums(&cfg), screen);
    let panel = size(px(PANEL_W), px(height));
    // A floating panel in the screen's bottom right corner, just above the bar whose tray the
    // Settings item came from.
    // An ordinary window (GNOME) is asked for with the kit's padding inside its size.
    #[cfg(target_os = "linux")]
    let frame = px(if super::overlay() { 2. } else { 2. + 2. * PAD });
    #[cfg(target_os = "linux")]
    let options = WindowOptions {
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(0.), px(0.)),
            size: size(panel.width + frame, panel.height + frame),
        })),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("taptoyap-settings".to_string()),
        kind: super::kind(LayerShellOptions {
            namespace: "taptoyap-settings".to_string(),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::RIGHT,
            margin: Some((px(0.), px(GAP + PAD), px(GAP + PAD), px(0.))),
            // GPUI ends the app if a window of ours gets the keyboard before the desk has told it a key
            // map, which may be only at the next key press. Until then the mouse alone works the panel.
            keyboard_interactivity: match cx.keyboard_layout().name() {
                "unknown" => KeyboardInteractivity::None,
                _ => KeyboardInteractivity::OnDemand,
            },
            ..Default::default()
        }),
        ..Default::default()
    };
    // macOS has no layer shell: an ordinary window in the middle of the screen, which stays until
    // it is closed.
    #[cfg(target_os = "macos")]
    let options = WindowOptions {
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("Tap to Yap".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, panel, cx))),
        is_resizable: false,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        // Light or dark as the system says now, and as it says later.
        Theme::sync_system_appearance(Some(window), cx);
        window
            .observe_window_appearance(|window, cx| Theme::sync_system_appearance(Some(window), cx))
            .detach();
        // The clear frame takes no clicks from the windows behind it.
        window.set_input_region(Some(&[Bounds {
            origin: point(px(PAD + 1.), px(PAD + 1.)),
            size: panel,
        }]));
        let view = cx.new(|cx| SettingsView::new(cfg, path, handle, state, window, cx));
        // The title bar's close button goes the way Done does: what is still typed is applied.
        #[cfg(target_os = "macos")]
        window.on_window_should_close(cx, {
            let view = view.downgrade();
            move |window, cx| view.update(cx, |view, cx| view.close(window, cx)).is_err()
        });
        *slot.borrow_mut() = Some((window.window_handle(), view.downgrade()));
        view
    })
    .detach_and_log_err(cx);
}

/// The core loaded `loaded`: an edit made elsewhere (by hand, by a script) reaches the open window.
pub fn reloaded(slot: &Slot, loaded: &Config, cx: &mut App) {
    let Some((window, view)) = slot.borrow().clone() else {
        return;
    };
    let _ = cx.update_window(window, |_, window, cx| {
        let _ = view.update(cx, |view, cx| view.reloaded(loaded, window, cx));
    });
}

/// The core said `event`: the open panel's stage follows the yap, and learns whether the
/// microphone may open.
pub fn watched(slot: &Slot, event: &Event, now: Instant, cx: &mut App) {
    let Some((window, view)) = slot.borrow().clone() else {
        return;
    };
    let _ = cx.update_window(window, |_, _, cx| {
        let _ = view.update(cx, |view, cx| view.watched(event, now, cx));
    });
}

/// Whether an open panel's "Hear me" has asked for the microphone.
pub fn hearing(slot: &Slot, cx: &App) -> bool {
    let view = slot.borrow().as_ref().and_then(|(_, view)| view.upgrade());
    view.is_some_and(|view| view.read(cx).hearing)
}

/// Why "Hear me" cannot open the microphone while the core is in `state`.
fn hear_refused(state: State) -> Option<&'static str> {
    match state {
        State::Idle => None,
        State::Off => Some("Tap to Yap is off."),
        State::Listening | State::Finishing => Some("A yap is running."),
    }
}

impl Drop for SettingsView {
    /// However the window goes, the microphone does not stay open for it.
    fn drop(&mut self) {
        if self.hearing {
            self.hear.hear(false);
        }
    }
}

/// One line of text in the tidy-up group. It applies when the field loses focus or Enter is
/// pressed, so a half-typed address is never the live endpoint.
struct TextField {
    title: &'static str,
    input: Entity<InputState>,
    get: fn(&Config) -> String,
    set: TextSetter,
}

type TextSetter = fn(&mut Config, Option<String>);
type Boxes = Rc<Vec<(Entity<InputState>, TextSetter)>>;

/// What picking a dropdown's choice does.
type Act = Rc<dyn Fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>)>;

/// One choice of a dropdown: its label, and what picking it does.
struct Choice {
    label: SharedString,
    act: Act,
}

/// A choice that sets one config field.
fn set(change: impl Fn(&mut Config) + 'static) -> Act {
    Rc::new(move |this, _, cx| this.model.update(cx, |m, cx| m.edit(cx, |c| change(c))))
}

/// The dropdown whose list is showing.
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Microphone,
    Engine,
    Language,
    Quiet,
    Style,
    ModelId,
}

/// What the tidy-up server's `/models` answered, for the model picker.
enum Models {
    /// No address yet, so nothing was asked.
    Idle,
    Reading,
    Listed(Vec<String>),
    /// Any failure: the model stays a plain text box.
    Failed,
}

/// Where the tidy-up model's box sits in `texts`.
const MODEL: usize = 1;

pub struct SettingsView {
    model: Entity<Model>,
    texts: Vec<TextField>,
    boxes: Boxes,
    open: Option<Pick>,
    /// The capture sources PipeWire offered when the microphone list last opened.
    sources: Vec<(String, String)>,
    models: Models,
    /// The address and key file the model list was last asked of.
    asked: Option<(Option<String>, Option<PathBuf>)>,
    focus: FocusHandle,
    /// The stage: the pop-up's card, which the core's events move.
    card: Card,
    /// "Hear me" is on: the core has the microphone open for this window.
    hearing: bool,
    /// When "Hear me" opened the microphone or last heard a voice, for the quiet that closes it.
    voice: Instant,
    /// Where the core is, which says whether the microphone may open.
    core: State,
    /// Why the microphone did not open, until the next try.
    problem: Option<String>,
    hear: Handle,
    last: Instant,
    /// The stage's frames are running (`animate`).
    ticking: bool,
    /// The keyboard: losing it after the reader had it is the reader going elsewhere.
    grip: Grip,
}

impl SettingsView {
    fn new(
        cfg: Config,
        path: PathBuf,
        handle: Handle,
        state: State,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let specs: [(&str, &str, _, _); 3] = [
            (
                "Address",
                "OpenAI-compatible /v1",
                (|c| c.endpoint.url.clone().unwrap_or_default()) as fn(&Config) -> String,
                (|c, v| c.endpoint.url = v) as TextSetter,
            ),
            (
                "Model",
                "model name",
                |c| c.endpoint.model.clone().unwrap_or_default(),
                |c, v| c.endpoint.model = v,
            ),
            (
                "Key file",
                "key file path",
                |c| {
                    c.endpoint
                        .key_file
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                },
                |c, v| c.endpoint.key_file = v.map(PathBuf::from),
            ),
        ];
        let texts: Vec<TextField> = specs
            .into_iter()
            .map(|(title, hint, get, set)| TextField {
                title,
                input: cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(hint)
                        .default_value(get(&cfg))
                }),
                get,
                set,
            })
            .collect();
        let hear = handle.clone();
        let model = cx.new(|_| Model {
            cfg,
            path,
            handle,
            error: None,
            reset: false,
            echoes: Echoes::default(),
        });
        cx.observe_in(&model, window, |this, model, window, cx| {
            // A save that cleared an error also sets the boxes back to what the file says.
            if model.update(cx, |m, _| std::mem::take(&mut m.reset)) {
                let cfg = model.read(cx).cfg.clone();
                this.show(&cfg, window, cx);
            }
            this.ask_models(cx);
            cx.notify();
        })
        .detach();
        let boxes: Boxes = Rc::new(texts.iter().map(|t| (t.input.clone(), t.set)).collect());
        for t in &texts {
            let (model, boxes) = (model.clone(), boxes.clone());
            cx.subscribe(&t.input, move |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    commit(&model, &boxes, cx);
                }
            })
            .detach();
        }
        // The stage shows it before anything moves, at this screen's scale.
        let mut card = Card::new();
        card.figure.picture(window.scale_factor());
        card.figure.draw();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut view = SettingsView {
            model,
            texts,
            boxes,
            open: None,
            sources: capture::sources(),
            models: Models::Idle,
            asked: None,
            focus,
            card,
            hearing: false,
            voice: Instant::now(),
            core: state,
            problem: None,
            hear,
            last: Instant::now(),
            ticking: false,
            grip: Grip::default(),
        };
        // Like any passing window, it goes when the reader goes elsewhere (not on macOS, where it
        // is an ordinary window). Its own dropdown lists and text boxes are drawn inside it, so
        // they never take the keyboard away.
        cx.observe_window_activation(window, |this, window, cx| {
            let now = Instant::now();
            if window.is_window_active() {
                this.grip.gained(now);
            } else if this.grip.lost(now) && cfg!(target_os = "linux") {
                this.close(window, cx);
            }
        })
        .detach();
        view.ask_models(cx);
        view
    }

    /// Start the stage's frames if they are not running; they stop themselves once nothing moves.
    fn animate(&mut self, cx: &mut Context<Self>) {
        if self.ticking {
            return;
        }
        self.ticking = true;
        self.last = Instant::now();
        cx.spawn(async move |this, cx| {
            while let Ok(Some(frame)) = this.update(cx, |view, cx| view.tick(cx)) {
                cx.background_executor().timer(frame).await;
            }
        })
        .detach();
    }

    /// Move the stage on: the bars and the figure. The time to the next frame, while there is one.
    fn tick(&mut self, cx: &mut Context<Self>) -> Option<Duration> {
        let now = Instant::now();
        // The quiet that ends a yap ends "Hear me" too.
        if self.hearing
            && let Some(secs) = self.model.read(cx).cfg.audio.quiet_end.secs()
            && now.duration_since(self.voice).as_secs_f32() >= secs
        {
            self.listen(false, cx);
        }
        let dt = card::frame_dt(&mut self.last, now);
        let full = self.model.read(cx).cfg.ui.popup == PopupStyle::Full;
        if self.card.tick(now, dt, full) {
            cx.notify();
        }
        for picture in self.card.figure.stale() {
            cx.drop_image(picture, None);
        }
        let awake = self.card.moves(full);
        self.ticking = self.hearing || awake;
        self.ticking
            .then_some(if awake { feel::FRAME } else { FRAME })
    }

    /// The core said something (see `watched`).
    fn watched(&mut self, event: &Event, now: Instant, cx: &mut Context<Self>) {
        if self.hearing && matches!(event, Event::Talking) {
            self.voice = now;
        }
        match event {
            Event::State(state) => {
                self.core = *state;
                if *state == State::Listening {
                    self.hearing = false;
                    self.card.reset();
                } else {
                    self.card.settle();
                }
                cx.notify();
                self.animate(cx);
            }
            Event::Failed(say) if self.hearing => {
                self.hearing = false;
                self.problem = Some(say.clone());
                cx.notify();
            }
            event if self.card.event(event, now) => {
                cx.notify();
                self.animate(cx);
            }
            // A sound during a yap wakes the stage too.
            _ if self.card.moves(false) => self.animate(cx),
            _ => {}
        }
    }

    /// "Hear me" went on or off: the microphone is open only between the two.
    fn listen(&mut self, on: bool, cx: &mut Context<Self>) {
        if on && hear_refused(self.core).is_some() || self.hearing == on {
            return;
        }
        self.hearing = on;
        if on {
            self.voice = Instant::now();
            self.card.reset();
            self.problem = None;
        }
        self.hear.hear(on);
        cx.notify();
        self.animate(cx);
    }

    /// Apply what is still typed, and close the panel.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.listen(false, cx);
        commit(&self.model, &self.boxes, cx);
        window.remove_window();
        // The app the person came from gets the keyboard back; macOS leaves it with this one.
        #[cfg(target_os = "macos")]
        cx.hide();
    }

    /// Ask the tidy-up server for its models when the address or the key file is new. It runs off
    /// the UI thread, within the endpoint's timeout, and only ever asks the address typed here.
    fn ask_models(&mut self, cx: &mut Context<Self>) {
        let endpoint = self.model.read(cx).cfg.endpoint.clone();
        let asked = (endpoint.url.clone(), endpoint.key_file.clone());
        if self.asked.as_ref() == Some(&asked) {
            return;
        }
        self.asked = Some(asked.clone());
        if endpoint.url.is_none() {
            self.models = Models::Idle;
            return;
        }
        self.models = Models::Reading;
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move { endpoint::models(&endpoint) })
                .await;
            let _ = this.update(cx, |this, cx| {
                // An answer for an address that has since changed is not this one's.
                if this.asked.as_ref() == Some(&asked) {
                    this.models = list.map_or(Models::Failed, Models::Listed);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Show an edit made elsewhere.
    fn reloaded(&mut self, loaded: &Config, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.update(cx, |m, cx| m.take(loaded, cx)) {
            self.show(loaded, window, cx);
        }
    }

    /// Set each text box that no longer says what `loaded` says to it.
    fn show(&mut self, loaded: &Config, window: &mut Window, cx: &mut Context<Self>) {
        for t in &self.texts {
            let now = (t.get)(loaded);
            if t.input.read(cx).value().trim() != now {
                t.input.update(cx, |i, cx| i.set_value(now, window, cx));
            }
        }
    }

    /// A row with an on/off switch.
    fn flag(
        &self,
        id: &'static str,
        label: &'static str,
        get: fn(&Config) -> bool,
        set: fn(&mut Config, bool),
        cx: &App,
    ) -> Div {
        let (on, model) = (get(&self.model.read(cx).cfg), self.model.clone());
        let switch = Switch::new(id)
            .checked(on)
            .on_click(move |on, _, cx| model.update(cx, |m, cx| m.edit(cx, |cfg| set(cfg, *on))));
        row(label, switch)
    }

    /// Opens or closes a dropdown's list. It acts on mouse-down and stops it, so the panel's own
    /// mouse-down (which closes an open list) does not run first and take the list away.
    fn opener(
        &self,
        pick: Pick,
        cx: &mut Context<Self>,
    ) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.open = (this.open != Some(pick)).then_some(pick);
            if pick == Pick::Microphone {
                this.sources = capture::sources();
            }
            cx.stop_propagation();
            cx.notify();
        })
    }

    /// A dropdown's list, laid over what lies below it, `top` pixels under its anchor.
    fn list(&self, choices: Vec<Choice>, top: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let (popup, line, hover) = {
            let t = cx.theme();
            (t.popover, t.border, t.list_hover)
        };
        let rows = choices.into_iter().enumerate().map(|(i, choice)| {
            let Choice { label, act } = choice;
            div()
                .id(("choice", i))
                .h(px(7. * UNIT))
                .px(px(2. * UNIT))
                .flex()
                .items_center()
                .gap(px(2. * UNIT))
                .cursor_pointer()
                .hover(|s| s.bg(hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.open = None;
                        act(this, window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(div().truncate().child(label))
        });
        deferred(
            div()
                .id("choices")
                .absolute()
                .top(px(top))
                .left_0()
                .w_full()
                .max_h(px(48. * UNIT))
                .overflow_y_scroll()
                .occlude()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(line)
                .bg(popup)
                .shadow_md()
                .children(rows),
        )
        .with_priority(1)
    }

    /// A dropdown showing `label`; its list opens
    /// over what lies below. A disabled one is dimmed and does nothing.
    fn select(
        &self,
        pick: Pick,
        label: SharedString,
        choices: Vec<Choice>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let (line, field, quiet, radius) = {
            let t = cx.theme();
            (t.input, t.background, t.muted_foreground, t.radius)
        };
        let shown = div()
            .h(px(ROW))
            .px(px(2. * UNIT))
            .flex()
            .items_center()
            .gap(px(2. * UNIT))
            .rounded(radius)
            .border_1()
            .border_color(line)
            .bg(field)
            .when(enabled, |d| {
                d.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, self.opener(pick, cx))
            })
            .child(div().flex_1().truncate().child(label))
            .child(div().flex_none().text_color(quiet).child("▾"));
        let open = enabled && self.open == Some(pick);
        div()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .when(!enabled, |d| d.opacity(0.5))
            .child(shown)
            .when(open, |d| d.child(self.list(choices, ROW + UNIT, cx)))
    }

    fn microphone(&self, cx: &mut Context<Self>) -> Div {
        let chosen = self.model.read(cx).cfg.audio.source.clone();
        let mut listed = self.sources.clone();
        // A source the file names that is not plugged in stays visible instead of passing for the default.
        if let Some(name) = &chosen
            && !listed.iter().any(|(n, _)| n == name)
        {
            listed.push((name.clone(), format!("{name} (not connected)")));
        }
        let mut choices = vec![Choice {
            label: "The default".into(),
            act: set(|c| c.audio.source = None),
        }];
        choices.extend(listed.iter().map(|(name, description)| {
            let name = Some(name.clone());
            Choice {
                label: description.clone().into(),
                act: set(move |c| c.audio.source = name.clone()),
            }
        }));
        let current = match &chosen {
            None => choices[0].label.clone(),
            Some(name) => listed
                .iter()
                .find(|(n, _)| n == name)
                .map_or_else(SharedString::default, |(_, d)| d.clone().into()),
        };
        row(
            "Microphone",
            self.select(Pick::Microphone, current, choices, true, cx),
        )
    }

    fn engine(&self, cx: &mut Context<Self>) -> Div {
        let cfg = &self.model.read(cx).cfg;
        let now = cfg.engine.name;
        let engines = transcribe::choices(cfg);
        let current = engines
            .iter()
            .find(|(_, k)| *k == now)
            .map_or(String::new(), |(l, _)| l.clone());
        let choices = engines
            .into_iter()
            .map(|(label, kind)| Choice {
                label: label.into(),
                act: set(move |c| c.engine.name = kind),
            })
            .collect();
        row(
            "Speech engine",
            self.select(Pick::Engine, current.into(), choices, true, cx),
        )
    }

    /// What you speak, only while the engine in use is told it.
    fn language(&self, cx: &mut Context<Self>) -> Option<Div> {
        let cfg = &self.model.read(cx).cfg;
        let now = cfg.engine.language;
        let languages = transcribe::languages(cfg);
        let (current, _) = languages.iter().find(|(_, l)| *l == now)?;
        let choices = languages
            .iter()
            .map(|&(label, language)| Choice {
                label: label.into(),
                act: set(move |c| c.engine.language = language),
            })
            .collect();
        Some(row(
            "Spoken language",
            self.select(Pick::Language, (*current).into(), choices, true, cx),
        ))
    }

    /// Only while the engine in use can do it.
    fn ums(&self, cx: &App) -> Option<[Div; 2]> {
        transcribe::can_leave_out_ums(&self.model.read(cx).cfg).then(|| {
            [
                self.flag("ums", "Leave out ums", UMS.0, UMS.1, cx),
                helper(LEFT_OUT, cx),
            ]
        })
    }

    /// How long a quiet ends a yap: a few usual lengths, and the file's own when it is another.
    fn quiet(&self, cx: &mut Context<Self>) -> Div {
        let now = self.model.read(cx).cfg.audio.quiet_end.secs();
        let mut lengths = vec![None, Some(2.), Some(3.), Some(5.), Some(8.), Some(12.)];
        if !lengths.contains(&now) {
            lengths.push(now);
            lengths.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        }
        let name = |s: Option<f32>| s.map_or("Off".to_string(), |s| format!("{s} s"));
        let choices = lengths
            .iter()
            .map(|&secs| Choice {
                label: name(secs).into(),
                act: set(move |c| {
                    c.audio.quiet_end = match secs {
                        Some(s) => QuietEnd::Secs(s),
                        None => QuietEnd::Word("off".into()),
                    }
                }),
            })
            .collect();
        row(
            "Stop after quiet",
            self.select(Pick::Quiet, name(now).into(), choices, true, cx),
        )
    }

    /// The pop-up's style.
    fn popup(&self, cx: &mut Context<Self>) -> Div {
        let now = self.model.read(cx).cfg.ui.popup;
        let styles = [
            ("Full", PopupStyle::Full),
            ("Super minimal", PopupStyle::Minimal),
        ];
        let choices = styles
            .iter()
            .map(|&(label, style)| Choice {
                label: label.into(),
                act: set(move |c| c.ui.popup = style),
            })
            .collect();
        let current = styles
            .iter()
            .find(|(_, s)| *s == now)
            .map_or("", |(l, _)| l);
        self.select(Pick::Style, current.into(), choices, true, cx)
    }

    /// The stage: the pop-up as the real one draws it, and what changes it.
    fn stage(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let popup = self.model.read(cx).cfg.ui.popup;
        let style = self.popup(cx);
        let (backdrop, radius) = {
            let t = cx.theme();
            (t.muted, t.radius)
        };
        let (width, height) = card::size(popup);
        let card = div()
            .w(px(width))
            .h(px(height))
            .child(self.card.render(popup, 1.0, window));
        // The card sits where the Full card's height leaves room for both styles, so the well
        // never changes size.
        let well = div()
            .w(px(STAGE_W))
            .h(px(STAGE_H))
            .flex_none()
            .p(px(4. * UNIT))
            .flex()
            .flex_col()
            .justify_between()
            .rounded(radius)
            .bg(backdrop)
            .child(
                div()
                    .h(px(card::FULL.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(card),
            )
            .child(self.hear_me(cx));
        let stacked = |label: &str, control: Div| {
            div()
                .flex()
                .flex_col()
                .gap(px(UNIT))
                .child(helper(label, cx))
                .child(div().child(control))
        };
        let side = div()
            .w(px(SIDE_W))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2. * UNIT))
            .child(stacked("Style", style))
            .child(self.flag(
                "clicks",
                "Audio feedback",
                |c| c.sounds.clicks,
                |c, on| c.sounds.clicks = on,
                cx,
            ));
        section("Pop-up", cx)
            .child(div().flex().gap(px(8. * UNIT)).child(well).child(side))
            .child(helper(
                "This is the pop-up itself. Pick a style and it changes here.",
                cx,
            ))
    }

    /// "Hear me": click it and the microphone is open, so the stage moves with your voice; click
    /// again to close it. Its size and its hint's slot never change with its state.
    fn hear_me(&self, cx: &mut Context<Self>) -> Div {
        let refused = hear_refused(self.core);
        let (line, field, ink, strong, strong_ink, quiet, radius) = {
            let t = cx.theme();
            (
                t.input,
                t.background,
                t.foreground,
                t.primary,
                t.primary_foreground,
                t.muted_foreground,
                t.radius,
            )
        };
        let hint = match (&self.problem, refused, self.hearing) {
            (Some(problem), _, _) => problem.clone(),
            (_, Some(why), _) => why.to_string(),
            (_, _, true) => "Say something. Nothing is typed or kept.".to_string(),
            _ => "Click to talk. The mic is closed otherwise.".to_string(),
        };
        let button = div()
            .w(px(HEAR_W))
            .h(px(ROW))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius)
            .border_1()
            .border_color(line)
            .bg(if self.hearing { strong } else { field })
            .text_color(if self.hearing { strong_ink } else { ink })
            .child(if self.hearing { "Stop" } else { "Hear me" })
            .when(refused.is_some(), |d| d.opacity(0.5))
            .when(refused.is_none(), |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.listen(!this.hearing, cx);
                        cx.stop_propagation();
                    }),
                )
            });
        div()
            .flex()
            .items_center()
            .gap(px(3. * UNIT))
            .child(button)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h(px(4. * UNIT))
                    .truncate()
                    .text_size(px(11.))
                    .line_height(px(4. * UNIT))
                    .text_color(quiet)
                    .child(hint),
            )
    }

    /// The tidy-up server: the switch heads it, and what it needs sits under it, dimmed while off.
    fn tidy(&self, cx: &mut Context<Self>) -> Div {
        let on = self.model.read(cx).cfg.tidy.on;
        let ids = match &self.models {
            Models::Listed(ids) => ids.clone(),
            _ => Vec::new(),
        };
        let (line, hover, quiet, radius) = {
            let t = cx.theme();
            (t.input, t.list_hover, t.muted_foreground, t.radius)
        };
        let mut rows = Vec::new();
        for (i, t) in self.texts.iter().enumerate() {
            let mut control = div()
                .relative()
                .flex()
                .gap(px(UNIT))
                .child(div().flex_1().min_w(px(0.)).child(Input::new(&t.input)));
            let mut choices = Vec::new();
            if i == MODEL && !ids.is_empty() {
                choices = ids
                    .iter()
                    .map(|id| {
                        let id = id.clone();
                        Choice {
                            label: id.clone().into(),
                            act: Rc::new(move |this, window, cx| {
                                this.texts[MODEL]
                                    .input
                                    .update(cx, |i, cx| i.set_value(id.clone(), window, cx));
                                commit(&this.model, &this.boxes, cx);
                            }),
                        }
                    })
                    .collect();
                control = control.child(
                    div()
                        .flex_none()
                        .size(px(ROW))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(radius)
                        .border_1()
                        .border_color(line)
                        .text_color(quiet)
                        .cursor_pointer()
                        .hover(|s| s.bg(hover))
                        .on_mouse_down(MouseButton::Left, self.opener(Pick::ModelId, cx))
                        .child("▾"),
                );
            }
            let open = !choices.is_empty() && self.open == Some(Pick::ModelId);
            let control = control.when(open, |d| d.child(self.list(choices, ROW + UNIT, cx)));
            rows.push(row_at(t.title, LABEL - 4. * UNIT, control));
        }
        let note = match &self.models {
            Models::Idle => {
                "If it fails, your words stay as heard. Only this address is contacted, and not \
                 encrypted: others on the network between can read it."
                    .into()
            }
            Models::Reading => "Reading the model list…".to_string(),
            Models::Listed(ids) => {
                format!("{} models there; type a name to use another.", ids.len())
            }
            Models::Failed => "Could not read the model list; type the name.".to_string(),
        };
        let server = div()
            .pl(px(4. * UNIT))
            .flex()
            .flex_col()
            .gap(px(UNIT))
            .when(!on, |d| d.opacity(0.5))
            .children(rows)
            .child(helper(&note, cx));
        section("Tidy-up", cx)
            .child(self.flag(
                "tidy",
                "Tidy up my words",
                |c| c.tidy.on,
                |c, on| c.tidy.on = on,
                cx,
            ))
            .child(server)
    }
}

fn credits(cx: &App) -> Div {
    let model = |(name, terms, source): (&'static str, &'static str, &'static str)| {
        div()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
            .child(terms)
            .child(source)
    };
    let text = div()
        .flex()
        .gap(px(8. * UNIT))
        .text_size(px(11.))
        .line_height(px(4. * UNIT))
        .text_color(cx.theme().muted_foreground)
        .children(CREDITS.map(model));
    section("About the models", cx).child(text)
}

/// Each model's name, its licence and converter, and where it came from.
const CREDITS: [(&str, &str, &str); 3] = [
    (
        "Whisper large-v3-turbo",
        "OpenAI, MIT licence, Copyright (c) 2022 OpenAI. Converted to GGUF Q5_K_M.",
        "https://huggingface.co/openai/whisper-large-v3-turbo",
    ),
    (
        "Cohere Transcribe 2.0 Nano",
        "Cohere Labs, Apache 2.0 (https://www.apache.org/licenses/LICENSE-2.0). Converted to GGUF Q8_0; the weights were not retrained.",
        "https://huggingface.co/CohereLabs/cohere-transcribe-2.0-nano",
    ),
    (
        "Parakeet TDT 0.6B v3",
        "NVIDIA, CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/). Converted to GGUF Q8_0; the weights were not retrained.",
        "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
    ),
];

/// A section: a quiet heading over its rows, which sit 4 px apart.
fn section(title: &str, cx: &App) -> Div {
    div().flex().flex_col().gap(px(UNIT)).child(
        div()
            .mb(px(UNIT))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().muted_foreground)
            .child(title.to_uppercase()),
    )
}

/// A line of helper text, which says one thing about the rows above it.
fn helper(text: &str, cx: &App) -> Div {
    div()
        .text_size(px(11.))
        .line_height(px(4. * UNIT))
        .text_color(cx.theme().muted_foreground)
        .child(text.to_string())
}

/// A row: its label on the column's left edge and its control on the control edge.
fn row(label: &'static str, control: impl IntoElement) -> Div {
    row_at(label, LABEL, control)
}

/// A row whose control edge is `label_w` from the column's edge.
fn row_at(label: &'static str, label_w: f32, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .min_h(px(ROW))
        .gap(px(2. * UNIT))
        .child(div().w(px(label_w - 2. * UNIT)).flex_none().child(label))
        .child(div().flex_1().min_w(px(0.)).child(control))
}

/// Apply what the text boxes hold, in one save. An empty box is an unset value.
fn commit(model: &Entity<Model>, boxes: &[(Entity<InputState>, TextSetter)], cx: &mut App) {
    let typed: Vec<_> = boxes
        .iter()
        .map(|(input, set)| {
            let text = input.read(cx).value().trim().to_string();
            (*set, Some(text).filter(|t| !t.is_empty()))
        })
        .collect();
    model.update(cx, |m, cx| {
        m.edit(cx, |c| typed.into_iter().for_each(|(set, v)| set(c, v)))
    });
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (status, tone) = match &self.model.read(cx).error {
            Some(e) => (e.clone(), cx.theme().danger),
            None => (
                "Changes are saved as you make them.".to_string(),
                cx.theme().muted_foreground,
            ),
        };
        let stage = self.stage(window, cx);
        let column = || {
            div()
                .w(px(COLUMN))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(MARGIN))
        };
        let (double_tap, key) = own_key();
        let left = column()
            .child(
                section("Trigger", cx)
                    .child(self.flag(
                        "earbud",
                        "Earbud tap",
                        |c| c.trigger.bluetooth_tap,
                        |c, on| c.trigger.bluetooth_tap = on,
                        cx,
                    ))
                    .children(double_tap.then(|| {
                        self.flag(
                            "super",
                            DOUBLE_TAP,
                            |c| c.trigger.super_double_tap,
                            |c, on| c.trigger.super_double_tap = on,
                            cx,
                        )
                    }))
                    .child(helper(TRIGGERS, cx))
                    .children(key.map(|how| helper(&how, cx))),
            )
            .child(
                section("Voice", cx)
                    .child(self.microphone(cx))
                    .child(helper(MICROPHONE, cx))
                    .child(self.engine(cx))
                    .children(self.language(cx))
                    .children(
                        transcribe::limits(&self.model.read(cx).cfg).map(|text| helper(&text, cx)),
                    )
                    .children(self.ums(cx).into_iter().flatten())
                    .child(self.flag("names", "Write names right", NAMES.0, NAMES.1, cx))
                    .child(helper(
                        "Each wrong spelling under \"said\" in your words list is typed as the name.",
                        cx,
                    ))
                    .child(self.quiet(cx)),
            );
        let right = column().child(self.tidy(cx));

        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // There is no menu to give the window its usual Command+W.
                let shut = event.keystroke.key == "w" && event.keystroke.modifiers.platform;
                if cfg!(target_os = "macos") && shut {
                    this.close(window, cx);
                } else if event.keystroke.key == "escape" {
                    match this.open.take() {
                        Some(_) => cx.notify(),
                        None => this.close(window, cx),
                    }
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.open.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(MARGIN))
                    .pt(px(MARGIN))
                    .pb(px(4. * UNIT))
                    .text_size(px(16.))
                    .line_height(px(6. * UNIT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                div()
                    .id("sections")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .px(px(MARGIN))
                    .child(div().pb(px(MARGIN)).child(stage))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8. * UNIT))
                            .child(left)
                            .child(right),
                    )
                    .child(div().py(px(MARGIN)).child(credits(cx))),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(MARGIN))
                    .py(px(4. * UNIT))
                    .child(div().text_size(px(11.)).text_color(tone).child(status))
                    .child(
                        Button::new("done")
                            .primary()
                            .label("Done")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::StubCapture;
    use crate::config::EngineKind;
    use crate::core::{self, Parts};
    use crate::event::{Bus, Event};
    use crate::transcribe::StubEngine;
    use crate::typing::StdoutSink;
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    fn config_event(events: &Receiver<Event>) -> Arc<Config> {
        while let Ok(e) = events.recv_timeout(Duration::from_secs(20)) {
            if let Event::Config(c) = e {
                return c;
            }
        }
        panic!("no reload arrived");
    }

    #[test]
    fn a_valid_change_lands_and_reloads_and_an_invalid_one_leaves_the_file_alone() {
        let dir = std::env::temp_dir().join(format!("taptoyap-settings-{}", std::process::id()));
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.engine.name = EngineKind::Stub;
        cfg.save(&path).unwrap();

        let bus = Bus::new();
        let events = bus.subscribe();
        let reader = path.clone();
        let (handle, _core) = core::spawn(
            Parts {
                config: cfg.clone(),
                load: Box::new(move || Config::load(&reader)),
                build: Box::new(|_| {
                    Ok((
                        Box::new(StubEngine),
                        Box::new(StubCapture {
                            chunk_ms: 100,
                            pace: Duration::from_millis(5),
                            loud_chunks: 0,
                        }),
                    ))
                }),
                sink: Box::new(StdoutSink),
            },
            bus,
        )
        .unwrap();

        cfg.sounds.clicks = false;
        apply(&path, &cfg, &handle).unwrap();
        assert!(!config_event(&events).sounds.clicks);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!Config::from_toml(&saved).unwrap().sounds.clicks);

        let mut bad = cfg.clone();
        bad.audio.quiet_end = QuietEnd::Secs(0.0);
        let err = apply(&path, &bad, &handle).unwrap_err();
        assert!(err.to_string().contains("quiet_end"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);

        // The next reload is the next valid change, so the invalid one never reached the core.
        cfg.ui.popup = PopupStyle::Minimal;
        apply(&path, &cfg, &handle).unwrap();
        assert_eq!(config_event(&events).ui.popup, PopupStyle::Minimal);
        for on in [true, false] {
            (NAMES.1)(&mut cfg, on);
            apply(&path, &cfg, &handle).unwrap();
            assert_eq!((NAMES.0)(&config_event(&events)), on);
            let saved = std::fs::read_to_string(&path).unwrap();
            assert_eq!(saved.contains("fix_names"), on, "{saved}");
            (UMS.1)(&mut cfg, on);
            apply(&path, &cfg, &handle).unwrap();
            assert_eq!((UMS.0)(&config_event(&events)), on);
        }
        // Tidy-up needs its endpoint, and with both the reload carries them.
        cfg.tidy.on = true;
        assert!(apply(&path, &cfg, &handle).is_err());
        cfg.endpoint.url = Some("http://tidy-host:8000/v1".into());
        cfg.endpoint.model = Some("tidy".into());
        apply(&path, &cfg, &handle).unwrap();
        let loaded = config_event(&events);
        assert!(loaded.tidy.on);
        assert_eq!(
            loaded.endpoint.url.as_deref(),
            Some("http://tidy-host:8000/v1")
        );
        assert!(!path.with_extension("toml.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn echoes_of_saves_are_not_outside_edits_and_other_loads_are() {
        let with = |clicks, tray| {
            let mut c = Config::default();
            c.sounds.clicks = clicks;
            c.ui.tray = tray;
            c
        };
        let (a, b, hand) = (with(true, true), with(false, true), with(true, false));
        // A, B, A saved in one drain: every echo is an echo, the stale B included.
        let mut echoes = Echoes::default();
        for c in [&a, &b, &a] {
            echoes.saved(c);
        }
        assert!(!echoes.outside(&a, &a));
        assert!(!echoes.outside(&b, &a));
        assert!(!echoes.outside(&a, &a));
        assert!(echoes.outside(&hand, &a));
    }

    #[test]
    fn the_panel_closes_when_the_keyboard_leaves_after_a_real_hold_and_not_on_a_bounce() {
        let t = Instant::now();
        let mut grip = Grip::default();
        // Sway gives the keyboard and takes it back at once when the pop-up closes.
        grip.gained(t);
        assert!(!grip.lost(t + Duration::from_millis(7)));
        // Never had it: nothing to lose.
        assert!(!grip.lost(t + Duration::from_secs(5)));
        // Had it for a while, then another window took it: the reader went elsewhere.
        grip.gained(t + Duration::from_secs(10));
        assert!(grip.lost(t + Duration::from_secs(12)));
        // A second loss is not a second leaving.
        assert!(!grip.lost(t + Duration::from_secs(13)));
    }

    #[test]
    fn the_panel_grows_by_coheres_rows_but_only_on_a_screen_known_to_have_the_room() {
        assert_eq!(panel_height(false, Some(1440.)), PANEL_H);
        assert_eq!(panel_height(true, Some(1440.)), PANEL_H + COHERE_H);
        assert_eq!(panel_height(true, Some(900.)), 900. - BAR_ROOM);
        assert_eq!(panel_height(true, None), panel_height(false, None));
    }

    #[test]
    fn the_panel_fits_its_screen_and_a_small_one_when_nobody_tells_the_height() {
        assert_eq!(panel_height(false, Some(1440.)), PANEL_H);
        assert_eq!(panel_height(false, Some(800.)), 800. - BAR_ROOM);
        assert_eq!(panel_height(false, Some(300.)), MIN_H);
        // A laptop's 768 px less Plasma's bar.
        assert!(panel_height(false, None) + 2. * PAD < 768. - 44.);
    }

    #[test]
    fn hear_me_opens_the_microphone_only_while_the_app_is_idle() {
        assert_eq!(hear_refused(State::Idle), None);
        assert!(hear_refused(State::Off).is_some());
        assert!(hear_refused(State::Listening).is_some());
        assert!(hear_refused(State::Finishing).is_some());
    }
}
