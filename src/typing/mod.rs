//! Where the yap's text goes. The core calls a `Sink` with the whole yap once it is over: the app
//! uses `TypingSink`, which puts the text into the focused app by clipboard plus paste key, and
//! leaves the words on the clipboard; `taptoyap listen` uses `StdoutSink`, which prints it.
//!
//! `TypingSink` is the `Sink` the core calls; it hands everything to one worker thread, so a
//! paste's waits never hold up the loop. The worker owns a `Typist`, a plain state machine that
//! `tick`s with the time passed in (a test needs no sleeps). The real compositor and clipboard
//! work is behind `Desk` (`desk.rs`).
//!
//! - One paste per yap: the core hands over the whole text once the yap is over.
//! - Modifiers: on Linux a paste waits 250 ms after the last trigger, so a Super still
//!   held from the double tap cannot turn the paste into Super+Ctrl+V. Release itself cannot be
//!   read (no keyboard access, by design); the compositor bind fires on release, and the
//!   trigger reaches the core right after it. A paste on macOS names its own modifiers, so it goes at once.
//! - Start window: with `only_start_window` on a desktop that tells (Hyprland, Sway, niri, KDE), the text
//!   lands only while the window the yap started in has focus, and waits otherwise, which the
//!   pop-up says (`Paste::Waiting`). Text still waiting 10 s after the yap ended goes to the
//!   clipboard, with an error and `Paste::Unpasted`.
//! - Clipboard: the words stay on it after the paste, whether or not the paste landed, so a miss
//!   is one Ctrl+V away. The clipboard as it was before is not kept or put back.
//! - Owing: the typist owes the person the text and the verdict on its paste until each
//!   is done or given up; `TypingSink::settle` waits for that, so quitting cannot cut a paste
//!   short.

#[cfg(target_os = "linux")]
mod desk;
#[cfg(target_os = "linux")]
mod keys;
#[cfg(target_os = "linux")]
mod kwin;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod serve;

#[cfg(target_os = "macos")]
use crate::macos::Desk as SessionDesk;
#[cfg(target_os = "linux")]
pub use desk::WaylandDesk;
#[cfg(target_os = "linux")]
use desk::WaylandDesk as SessionDesk;

use crate::config::{PasteKey, TypingConfig};
use crate::event::{Bus, Event, Paste};
use crate::{Error, Result};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The seam the core writes the yap's text to. Called from the core's thread only, and the text
/// arrives once: `end` gets the whole yap, read once by the engine and tidied, after the yap is
/// over.
pub trait Sink: Send {
    /// A control command that starts or stops a yap (or switches the app) arrived. Typing waits a
    /// beat after it, so a modifier still held by the trigger cannot leak into a paste.
    fn triggered(&mut self) {}
    /// A yap begins: the focus to guard is the one now, and `typing` is the config as of this
    /// yap (a reload before it is already in). The microphone is open, and the yap shows once this
    /// comes back: what the last one still owes may hold it for a moment.
    fn begin(&mut self, _typing: &TypingConfig) {}
    /// The yap is over: `text` is all of it, never empty.
    fn end(&mut self, text: &str);
}

/// The yap's text to stdout, one line.
pub struct StdoutSink;

impl Sink for StdoutSink {
    fn end(&mut self, text: &str) {
        println!("{}", plain(text));
    }
}

/// `text` as one line of visible characters, whichever engine or server wrote it. In a terminal an
/// Escape can end the paste's own protection and a control key runs what is on the line; a
/// direction mark or an invisible character makes a line read other than it is. The joiners and
/// the emoji mark stay: Persian and many emoji are written with them.
fn plain(text: &str) -> String {
    let seen: String = text
        .chars()
        .filter(|&c| c.is_whitespace() || !(c.is_control() || unseen(c)))
        .collect();
    seen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Unicode's direction marks and the characters it draws as nothing (Default_Ignorable), but for
/// U+200C, U+200D and U+FE0F.
fn unseen(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{115F}'..='\u{1160}' | '\u{17B4}'..='\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}' | '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0E}' | '\u{FEFF}' | '\u{FFA0}'
        | '\u{FFF0}'..='\u{FFFB}' | '\u{1BCA0}'..='\u{1BCA3}' | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E0FFF}')
}

/// Whether `text` stands right behind other words without a space: it begins with a mark that closes, or in a
/// script that has no spaces (Chinese, Japanese).
fn goes_on(text: &str) -> bool {
    text.starts_with(|c: char| {
        matches!(c, '.' | ',' | '!' | '?' | ';' | ':' | ')'
            | '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}')
    })
}

/// A window the compositor reports. `id` never names another window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub class: String,
}

/// A paste sent and not yet read by anyone: `at` is when, `before` the reads then.
struct Landing {
    text: String,
    before: u32,
    at: Instant,
}

/// The compositor, clipboard and virtual keyboard.
pub trait Desk: Send {
    /// The focused window; `None` when this compositor cannot say. A desktop with no window
    /// focused is a window with an empty id.
    fn focused(&mut self) -> Option<Window>;
    /// Put text on the clipboard; `sensitive` marks it so clipboard history skips it.
    fn set(&mut self, text: &str, sensitive: bool) -> Result<()>;
    /// Put the yap's text on the clipboard, marked sensitive, for one paste. A desk that can
    /// count the reads of it (`reads`) serves it itself.
    fn offer(&mut self, text: &str) -> Result<()> {
        self.set(text, true)
    }
    /// How many times a program has read the text `offer` put there, or `None` when this desk
    /// cannot count: a paste is then taken to have landed.
    fn reads(&mut self) -> Option<u32> {
        None
    }
    /// Send Ctrl+V, or Ctrl+Shift+V, to `window` (the id `focused` reported) when known.
    fn paste(&mut self, shift: bool, window: Option<&str>) -> Result<()>;
    /// Whether the cursor in `window` still stands right behind the last paste: no key and no click since.
    /// `false` where a desktop does not tell.
    fn right_behind(&mut self, _window: Option<&str>) -> bool {
        false
    }
}

/// On macOS the paste is a key press that carries its own modifiers (`macos/desk.rs`), whatever is held,
/// and the trigger is Command going up: there is nothing to wait for.
const AFTER_TRIGGER: Duration =
    Duration::from_millis(if cfg!(target_os = "macos") { 0 } else { 250 });
/// An app can take this long to ask for the clipboard after the paste key; none asked within it
/// and the paste went nowhere.
const READ_WITHIN: Duration = Duration::from_secs(2);
const END_GRACE: Duration = Duration::from_secs(10);
/// The most a yap waits until the last one's words are pasted, before it shows: on GNOME its pop-up
/// takes the keyboard, and with it their paste key.
const PASTED_WITHIN: Duration = Duration::from_secs(1);
/// What the pop-up says of words that no window took.
const NOWHERE: &str = "Went nowhere!";

const TERMINALS: &[&str] = &[
    "foot",
    "footclient",
    "org.codeberg.dnkl.foot",
    "kitty",
    "alacritty",
    "konsole",
    "org.kde.konsole",
    "org.gnome.console",
    "org.gnome.ptyxis",
    "urxvt",
];

/// The name a person knows an app by, from its window class: the last dotted part
/// (`org.mozilla.firefox` is `firefox`). macOS gives the name itself, dots and all (`zoom.us`).
fn app_name(class: &str) -> &str {
    if cfg!(target_os = "macos") {
        return class;
    }
    class.rsplit('.').next().unwrap_or(class)
}

/// What the pop-up says of words that did not land: why, and where they are.
#[cfg(target_os = "linux")]
fn not_typed(why: &str, kept: bool) -> String {
    let stop = if why.ends_with('!') { "" } else { "." };
    let now = if kept {
        "It's on your clipboard."
    } else {
        "Nothing was typed."
    };
    format!("{why}{stop} {now}")
}
#[cfg(target_os = "macos")]
fn not_typed(_why: &str, _kept: bool) -> String {
    crate::macos::not_typed().into()
}

/// Parts of a class that mark a terminal. "term" is xterm, wezterm, terminator, xfce4-terminal,
/// lxterminal, qterminal and the like; a wrong guess costs a plain-text paste (Ctrl+Shift+V in a
/// toolkit app), a missed terminal costs the yap (a raw `^V` pastes nothing).
const TERMINAL_PARTS: &[&str] = &["term", "ghostty", "tilix"];

/// Terminals take Ctrl+Shift+V: a plain Ctrl+V reaches their program as a raw `^V`. `extra` is
/// the config's own list, for a class neither the built-in names nor parts cover.
fn is_terminal(class: &str, extra: &[String]) -> bool {
    let class = class.to_lowercase();
    TERMINALS.contains(&class.as_str())
        || TERMINAL_PARTS.iter().any(|part| class.contains(part))
        || extra.iter().any(|c| c.to_lowercase() == class)
}

pub struct Typist<D: Desk> {
    desk: D,
    key: PasteKey,
    terminals: Vec<String>,
    only_start_window: bool,
    report: Box<dyn Fn(String) + Send>,
    /// Told where the words stand while they wait or when they did not land (the pop-up says so).
    paste: Box<dyn Fn(Paste) + Send>,
    /// `Paste::Waiting` was told and neither `Landed` nor `Unpasted` has followed.
    waiting: bool,
    /// The paste key went out and no read of the text has been seen since.
    landing: Option<Landing>,
    /// The window the yap started in, when the compositor says; `None` when it does not.
    start: Option<Window>,
    /// The yap's text, until it is pasted.
    text: Option<String>,
    /// No key before this: the trigger's modifiers.
    ready_at: Instant,
    /// The yap ended at this time; the text and the verdict on the paste are still owed.
    ended: Option<Instant>,
}

impl<D: Desk> Typist<D> {
    pub fn new(
        desk: D,
        cfg: &TypingConfig,
        report: Box<dyn Fn(String) + Send>,
        now: Instant,
    ) -> Typist<D> {
        Typist {
            desk,
            key: cfg.paste_key,
            terminals: cfg.terminals.clone(),
            only_start_window: cfg.only_start_window,
            report,
            paste: Box::new(|_| {}),
            waiting: false,
            landing: None,
            start: None,
            text: None,
            ready_at: now,
            ended: None,
        }
    }

    /// Where to tell the pop-up how the words stand; by default nobody is told.
    pub fn on_paste(&mut self, paste: Box<dyn Fn(Paste) + Send>) {
        self.paste = paste;
    }

    pub fn triggered(&mut self, now: Instant) {
        self.ready_at = self.ready_at.max(now + AFTER_TRIGGER);
    }

    /// The `typing` config as of the yap that is beginning: a yap runs as it began, never
    /// half-way through a reload.
    pub fn apply(&mut self, cfg: &TypingConfig) {
        self.key = cfg.paste_key;
        self.terminals = cfg.terminals.clone();
        self.only_start_window = cfg.only_start_window;
    }

    pub fn begin(&mut self) {
        // The last yap's leftovers are owed first: its text.
        self.landing = None;
        self.give_up();
        self.ended = None;
        self.start = self.desk.focused().filter(|w| !w.id.is_empty());
    }

    /// The yap is over and this is all of it.
    pub fn end(&mut self, text: String, now: Instant) {
        let text = plain(&text);
        if !text.is_empty() {
            self.text = Some(text);
        }
        self.ended = Some(now);
    }

    /// Whether anything is still owed: the text or the verdict on its paste. Each ends within
    /// `END_GRACE` plus `READ_WITHIN` of the yap's end.
    pub fn owes(&self) -> bool {
        self.text.is_some() || self.ended.is_some()
    }

    /// Type what can be typed, give up on what waited too long, judge the paste when due.
    pub fn tick(&mut self, now: Instant) {
        self.judge(now);
        if self.text.is_some() && now >= self.ready_at {
            let cur = self.desk.focused();
            // Another window has focus: the text waits for the start window.
            let away = self.only_start_window
                && self
                    .start
                    .as_ref()
                    .is_some_and(|s| cur.as_ref().is_none_or(|w| w.id != s.id));
            if away && !self.waiting {
                self.waiting = true;
                let app = self.start.as_ref().map_or("", |s| app_name(&s.class));
                (self.paste)(Paste::Waiting(app.into()));
            }
            if !away && let Some(text) = self.text.take() {
                self.land(text, cur.as_ref(), now);
            }
        }
        let Some(ended) = self.ended else { return };
        if self.text.is_some() {
            if now >= ended + END_GRACE {
                self.give_up();
            }
        } else if self.landing.is_none() {
            self.ended = None;
        }
    }

    /// A paste is taken in when a program reads the text after the key went out. None within
    /// `READ_WITHIN` and the pop-up says it went nowhere, with the Problem cue. The words are on
    /// the clipboard either way.
    fn judge(&mut self, now: Instant) {
        let Some((before, at)) = self.landing.as_ref().map(|l| (l.before, l.at)) else {
            return;
        };
        if self.desk.reads().is_none_or(|n| n > before) {
            eprintln!(
                "taptoyap: the paste was read {} ms after its key",
                (now - at).as_millis()
            );
            self.landing = None;
        } else if now >= at + READ_WITHIN
            && let Some(l) = self.landing.take()
        {
            eprintln!(
                "taptoyap: the paste was not read in {} ms",
                READ_WITHIN.as_millis()
            );
            let why = Error::new("the paste went nowhere; the words wait on the clipboard");
            self.unpasted(&l.text, why.say(NOWHERE), true);
        }
    }

    fn land(&mut self, text: String, cur: Option<&Window>, now: Instant) {
        let window = cur.map(|w| w.id.as_str());
        let shift = match self.key {
            PasteKey::Auto => cur.is_some_and(|w| is_terminal(&w.class, &self.terminals)),
            PasteKey::CtrlV => false,
            PasteKey::CtrlShiftV => true,
        };
        let (mut offered, mut before) = (false, None);
        let spaced = self.desk.right_behind(window) && !goes_on(&text);
        let typed = if spaced { &format!(" {text}") } else { &text };
        let sent = self.desk.offer(typed).and_then(|()| {
            offered = true;
            before = self.desk.reads();
            self.desk.paste(shift, window)
        });
        match sent {
            Ok(()) => {
                if std::mem::take(&mut self.waiting) {
                    (self.paste)(Paste::Landed);
                }
                self.landing = before.map(|before| Landing {
                    text,
                    before,
                    at: now,
                });
            }
            Err(e) => self.unpasted(&text, e.say("Not typed"), offered),
        }
    }

    /// The words did not land: the log gets the exact reason, the pop-up the plain one, and the
    /// clipboard the words (`offered`: it has them already). They are not marked sensitive there: they
    /// are the person's to keep, and history may show them.
    fn unpasted(&mut self, text: &str, why: Error, offered: bool) {
        (self.report)(format!("typing: {why}"));
        let set = self.desk.set(text, false);
        if let Err(e) = &set {
            (self.report)(format!("typing: {e}"));
        }
        self.waiting = false;
        let kept = offered || set.is_ok();
        (self.paste)(Paste::Unpasted(not_typed(why.plain(), kept)));
    }

    /// Text that never found its window goes to the clipboard, with an error.
    fn give_up(&mut self) {
        if let Some(text) = self.text.take() {
            let why = Error::new("these words did not land; they wait on the clipboard");
            self.unpasted(&text, why.say(NOWHERE), false);
        }
    }
}

enum Msg {
    Triggered(Instant),
    /// Answer on this channel when it is taken: all that came before is done.
    Begin(TypingConfig, Sender<()>),
    End {
        text: String,
        at: Instant,
    },
    /// Answer on this channel once nothing is owed.
    Settle(Sender<()>),
}

/// The typing `Sink`: a handle to the worker thread that owns the `Typist`. Clones share the
/// worker.
#[derive(Clone)]
pub struct TypingSink {
    tx: Sender<Msg>,
}

impl TypingSink {
    /// Start the worker on the real desk. Problems become `Event::Error` on `bus`. The typing
    /// config arrives with each yap (`begin`).
    ///
    /// The worker is watched like the core thread: if it panics, the process says so and exits
    /// non-zero (the user service restarts it), since every later yap's words would otherwise
    /// be dropped without a word.
    pub fn start(bus: Bus) -> TypingSink {
        let told = bus.clone();
        let report: Box<dyn Fn(String) + Send> = Box::new(move |e| bus.publish(Event::Error(e)));
        let paste: Box<dyn Fn(Paste) + Send> = Box::new(move |p| told.publish(Event::Paste(p)));
        let (sink, worker) = Self::spawn(SessionDesk::default(), report, paste);
        watch(worker, || {
            eprintln!("taptoyap: the typing thread panicked, so no words could be typed");
            std::process::exit(1);
        });
        sink
    }

    pub fn with_desk<D: Desk + 'static>(desk: D, report: Box<dyn Fn(String) + Send>) -> TypingSink {
        Self::spawn(desk, report, Box::new(|_| {})).0
    }

    fn spawn<D: Desk + 'static>(
        desk: D,
        report: Box<dyn Fn(String) + Send>,
        paste: Box<dyn Fn(Paste) + Send>,
    ) -> (TypingSink, JoinHandle<()>) {
        let (tx, rx) = channel();
        let mut typist = Typist::new(desk, &TypingConfig::default(), report, Instant::now());
        typist.on_paste(paste);
        let worker = std::thread::spawn(move || {
            let mut waiting = Vec::new();
            loop {
                // The clock matters only while something is owed; otherwise sleep until told.
                let next = if typist.owes() {
                    rx.recv_timeout(Duration::from_millis(50))
                } else {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                match next {
                    Ok(Msg::Triggered(t)) => typist.triggered(t),
                    Ok(Msg::Begin(c, taken)) => {
                        let _ = taken.send(());
                        typist.apply(&c);
                        typist.begin();
                    }
                    Ok(Msg::End { text, at }) => typist.end(text, at),
                    Ok(Msg::Settle(answer)) => waiting.push(answer),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                typist.tick(Instant::now());
                if !typist.owes() {
                    for answer in waiting.drain(..) {
                        let _ = answer.send(());
                    }
                }
            }
        });
        (TypingSink { tx }, worker)
    }

    /// Wait until the typist owes nothing: the text landed or went to the clipboard, and the
    /// verdict on its paste is in. Gives up after `within`. Call it after the last `end`, before the
    /// process exits.
    pub fn settle(&self, within: Duration) {
        let (answer, done) = channel();
        if self.tx.send(Msg::Settle(answer)).is_ok() {
            let _ = done.recv_timeout(within);
        }
    }
}

/// Runs `ended` when `worker` ends by panicking. A worker that ends because every sink was
/// dropped is a normal end: nothing is left to type.
fn watch(worker: JoinHandle<()>, ended: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        if worker.join().is_err() {
            ended();
        }
    });
}

impl Sink for TypingSink {
    fn triggered(&mut self) {
        let _ = self.tx.send(Msg::Triggered(Instant::now()));
    }

    fn begin(&mut self, typing: &TypingConfig) {
        let (taken, is_taken) = channel();
        if self.tx.send(Msg::Begin(typing.clone(), taken)).is_ok() {
            let _ = is_taken.recv_timeout(PASTED_WITHIN);
        }
    }

    fn end(&mut self, text: &str) {
        let _ = self.tx.send(Msg::End {
            text: text.to_string(),
            at: Instant::now(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct World {
        focus: Option<Window>,
        clipboard: Option<String>,
        /// What the focused app received, in order.
        typed: Vec<String>,
        keys: Vec<bool>,
        sensitive: bool,
        reports: Vec<String>,
        /// What the typist told the pop-up.
        pastes: Vec<Paste>,
        /// What the desk counts of reads of the offered text; `None` is a desk that cannot count.
        reads: Option<u32>,
        /// A paste is read by the app (the count goes up when the key goes out).
        reads_on_paste: bool,
        /// The next paste fails.
        fail_paste: bool,
        /// Why, when the desktop does not let the app type.
        refused: Option<&'static str>,
        /// The clipboard takes nothing.
        no_clipboard: bool,
        /// The desk panics when asked for the focused window.
        panic_on_focus: bool,
        /// Nothing was pressed or clicked since the last paste into this window.
        untouched: Option<String>,
        /// How long a paste takes.
        slow: Duration,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<World>>);

    fn win(id: &str, class: &str) -> Option<Window> {
        Some(Window {
            id: id.into(),
            class: class.into(),
        })
    }

    impl Desk for Fake {
        fn focused(&mut self) -> Option<Window> {
            let (focus, boom) = {
                let w = self.0.lock().unwrap();
                (w.focus.clone(), w.panic_on_focus)
            };
            assert!(!boom, "the desk fell over");
            focus
        }
        fn set(&mut self, text: &str, sensitive: bool) -> Result<()> {
            let mut w = self.0.lock().unwrap();
            if w.no_clipboard {
                return Err(Error::new("wl-copy: gone").say("wl-copy is missing"));
            }
            w.sensitive = sensitive;
            w.clipboard = Some(text.to_string());
            Ok(())
        }
        fn paste(&mut self, shift: bool, window: Option<&str>) -> Result<()> {
            let slow = self.0.lock().unwrap().slow;
            std::thread::sleep(slow);
            let mut w = self.0.lock().unwrap();
            if w.fail_paste {
                let e = Error::new("no paste");
                return Err(match w.refused {
                    Some(why) => e.say(why),
                    None => e,
                });
            }
            let Some(text) = w.clipboard.clone() else {
                panic!("pasted an empty clipboard");
            };
            w.typed.push(text);
            w.keys.push(shift);
            w.untouched = window.map(String::from);
            if w.reads_on_paste {
                w.reads = w.reads.map(|n| n + 1);
            }
            Ok(())
        }
        fn reads(&mut self) -> Option<u32> {
            self.0.lock().unwrap().reads
        }
        fn right_behind(&mut self, window: Option<&str>) -> bool {
            let w = self.0.lock().unwrap();
            window.is_some() && w.untouched.as_deref() == window
        }
    }

    fn typist(fake: &Fake, cfg: TypingConfig, t0: Instant) -> Typist<Fake> {
        let (world, told) = (fake.0.clone(), fake.0.clone());
        let mut t = Typist::new(
            fake.clone(),
            &cfg,
            Box::new(move |e| world.lock().unwrap().reports.push(e)),
            t0,
        );
        t.on_paste(Box::new(move |p| told.lock().unwrap().pastes.push(p)));
        t
    }

    fn ms(t0: Instant, n: u64) -> Instant {
        t0 + Duration::from_millis(n)
    }

    fn held(text: &str) -> String {
        text.to_string()
    }

    fn nowhere() -> Paste {
        Paste::Unpasted(not_typed(NOWHERE, true))
    }

    #[test]
    fn the_text_lands_in_one_paste_with_umlauts_and_the_words_stay_on_the_clipboard() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("my own copy"));
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("Schöne Grüße und Ölpreise.".into(), ms(t0, 0));
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 1_900)); // a slow app is still reading it
        assert_eq!(
            fake.0.lock().unwrap().clipboard,
            Some(held("Schöne Grüße und Ölpreise."))
        );
        t.tick(ms(t0, 2_100));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.typed, ["Schöne Grüße und Ölpreise."]);
        assert_eq!(w.keys, [false]);
        assert_eq!(
            w.clipboard,
            Some(held("Schöne Grüße und Ölpreise.")),
            "a paste that landed (or only looked it) is one Ctrl+V away"
        );
        assert!(w.reports.is_empty());
    }

    #[test]
    fn no_control_or_unseen_character_reaches_the_paste() {
        let pasted = |text: &str| {
            let (fake, t0) = (Fake::default(), Instant::now());
            fake.0.lock().unwrap().focus = win("t", "foot");
            let mut t = typist(&fake, TypingConfig::default(), t0);
            t.begin();
            t.end(text.into(), t0);
            t.tick(t0);
            t.tick(ms(t0, 2_100));
            assert!(!t.owes());
            fake.0.lock().unwrap().typed.join("|")
        };
        assert_eq!(
            pasted("a\u{1b}[201~b\u{f}c\u{3}\u{8}\u{7f}\u{9b}d"),
            "a[201~bcd"
        );
        assert_eq!(
            pasted("one\r\ntwo\tthree\u{2028}four\u{85}five"),
            "one two three four five"
        );
        assert_eq!(
            pasted("a\u{202e}b\u{2066}c\u{200b}d\u{feff}e\u{e0041}f"),
            "abcdef"
        );
        assert_eq!(
            pasted("\u{1b}\u{200b}"),
            "",
            "nothing visible is nothing to paste"
        );
        for kept in [
            "Schöne Grüße, 50 € (a|b);",
            "👩\u{200d}💻 ❤\u{fe0f}",
            "می\u{200c}خواهم",
            "日本語",
        ] {
            assert_eq!(pasted(kept), kept);
        }
    }

    #[test]
    fn a_typing_thread_that_panics_is_noticed_and_one_that_ends_quietly_is_not() {
        let fake = Fake::default();
        fake.0.lock().unwrap().panic_on_focus = true;
        let (mut sink, worker) =
            TypingSink::spawn(fake.clone(), Box::new(|_| {}), Box::new(|_| {}));
        let (noticed, rx) = channel();
        watch(worker, move || noticed.send(()).unwrap());
        sink.begin(&TypingConfig::default());
        rx.recv_timeout(Duration::from_secs(60))
            .expect("the panic was never noticed");

        // Every sink dropped: the worker returns, and the watcher stays quiet.
        let (sink, worker) = TypingSink::spawn(Fake::default(), Box::new(|_| {}), Box::new(|_| {}));
        let (noticed, rx) = channel();
        watch(worker, move || noticed.send(()).unwrap());
        drop(sink);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(60)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_yap_right_behind_another_begins_with_a_space_unless_something_was_pressed_between() {
        let (fake, t0) = (Fake::default(), Instant::now());
        let mut t = typist(&fake, TypingConfig::default(), t0);
        let mut yap = |app: &str, text: &str| {
            fake.0.lock().unwrap().focus = win(app, app);
            t.begin();
            t.end(text.into(), t0);
            t.tick(ms(t0, 0));
            t.tick(ms(t0, 2_100));
            fake.0.lock().unwrap().typed.pop().unwrap()
        };
        assert_eq!(yap("notes", "So, um."), "So, um.");
        assert_eq!(yap("notes", "I don't know."), " I don't know.");
        assert_eq!(yap("chat", "Hello."), "Hello.", "another app");
        assert_eq!(yap("chat", "And more."), " And more.");
        assert_eq!(yap("chat", ", or less."), ", or less.");
        assert_eq!(yap("chat", "日本語"), "日本語");
        // The message is sent with a key or a click.
        fake.0.lock().unwrap().untouched = None;
        assert_eq!(yap("chat", "Next."), "Next.");
        // Words that do not land wait on the clipboard as they were said.
        fake.0.lock().unwrap().fail_paste = true;
        t.begin();
        t.end("Not typed.".into(), t0);
        t.tick(ms(t0, 0));
        assert_eq!(fake.0.lock().unwrap().clipboard, Some(held("Not typed.")));
    }

    #[test]
    fn a_terminal_gets_ctrl_shift_v() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("t", "foot");
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("ls".into(), ms(t0, 0));
        t.tick(ms(t0, 0));
        assert_eq!(fake.0.lock().unwrap().keys, [true]);
    }

    #[test]
    fn every_terminal_gets_ctrl_shift_v_and_no_other_window_does() {
        let class_gets_shift = |class: &str| {
            let (fake, t0) = (Fake::default(), Instant::now());
            fake.0.lock().unwrap().focus = win("a", class);
            let mut t = typist(&fake, TypingConfig::default(), t0);
            t.begin();
            t.end("hi".into(), t0);
            t.tick(ms(t0, 0));
            let shift = fake.0.lock().unwrap().keys.clone();
            assert_eq!(shift.len(), 1, "{class}");
            shift[0]
        };
        for terminal in [
            "terminator",
            "xfce4-terminal",
            "lxterminal",
            "qterminal",
            "com.gexperts.Tilix",
            "foot",
        ] {
            assert!(class_gets_shift(terminal), "{terminal}");
        }
        for other in ["firefox", "code", "org.gnome.TextEditor", "Slack"] {
            assert!(!class_gets_shift(other), "{other}");
        }
    }

    #[test]
    fn a_class_in_typing_terminals_gets_ctrl_shift_v_and_another_still_gets_ctrl_v() {
        let t0 = Instant::now();
        let listed = TypingConfig {
            terminals: vec!["Studio.Dropdown".into()],
            ..TypingConfig::default()
        };
        // A dropdown terminal's class is no built-in: unlisted it takes Ctrl+V, listed Ctrl+Shift+V.
        for (class, shift, cfg) in [
            ("studio.dropdown", true, listed.clone()),
            ("studio.dropdown", false, TypingConfig::default()),
            ("firefox", false, listed),
        ] {
            let fake = Fake::default();
            fake.0.lock().unwrap().focus = win("w", class);
            let mut t = typist(&fake, cfg, t0);
            t.begin();
            t.end("ls".into(), ms(t0, 0));
            t.tick(ms(t0, 0));
            assert_eq!(fake.0.lock().unwrap().keys, [shift], "{class}");
        }
    }

    #[test]
    fn a_yap_pastes_by_the_config_of_its_beginning_and_before_the_next_one_shows() {
        let fake = Fake::default();
        fake.0.lock().unwrap().focus = win("a", "firefox");
        fake.0.lock().unwrap().slow = Duration::from_millis(50);
        let world = fake.0.clone();
        let mut sink = TypingSink::with_desk(
            fake.clone(),
            Box::new(move |e| world.lock().unwrap().reports.push(e)),
        );
        // A reload, then a yap at once: the paste already uses the new key.
        let reload = TypingConfig {
            paste_key: PasteKey::CtrlShiftV,
            ..TypingConfig::default()
        };
        sink.begin(&reload);
        sink.end("one");
        sink.begin(&TypingConfig::default());
        // The next one's pop-up opens here, and takes the keyboard on GNOME.
        assert_eq!(fake.0.lock().unwrap().typed, ["one"]);
        assert_eq!(fake.0.lock().unwrap().keys, [true]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_paste_does_not_wait_after_the_trigger_on_a_mac() {
        let (fake, t0) = (Fake::default(), Instant::now());
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.triggered(t0);
        t.end("hi".into(), t0);
        t.tick(t0);
        assert_eq!(fake.0.lock().unwrap().typed, ["hi"]);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nothing_is_pasted_until_250_ms_after_the_trigger() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("a", "firefox");
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.triggered(t0);
        t.begin();
        t.end("hi".into(), t0);
        t.tick(ms(t0, 249));
        assert!(fake.0.lock().unwrap().typed.is_empty());
        t.tick(ms(t0, 250));
        assert_eq!(fake.0.lock().unwrap().typed, ["hi"]);
    }

    #[test]
    fn the_text_waits_while_another_window_has_focus_and_lands_when_it_returns() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("a", "firefox");
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "foot");
        t.end("one two".into(), t0);
        t.tick(ms(t0, 0));
        assert!(fake.0.lock().unwrap().typed.is_empty());
        // The pop-up is told once, by the app's name, however many ticks the wait takes.
        t.tick(ms(t0, 50));
        assert_eq!(
            fake.0.lock().unwrap().pastes,
            [Paste::Waiting("firefox".into())]
        );
        fake.0.lock().unwrap().focus = win("a", "firefox");
        t.tick(ms(t0, 200));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.typed, ["one two"]);
        assert_eq!(w.pastes, [Paste::Waiting("firefox".into()), Paste::Landed]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_app_is_named_by_the_last_part_of_its_class() {
        assert_eq!(app_name("org.mozilla.firefox"), "firefox");
        assert_eq!(app_name("foot"), "foot");
        assert_eq!(app_name(""), "");
    }

    #[test]
    fn text_that_never_finds_its_window_ends_on_the_clipboard() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("mine"));
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "foot");
        t.end("lost words".into(), t0);
        t.tick(ms(t0, 9_000));
        assert!(fake.0.lock().unwrap().reports.is_empty());
        t.tick(ms(t0, 10_000));
        // The window comes back too late: nothing is typed.
        fake.0.lock().unwrap().focus = win("a", "firefox");
        t.tick(ms(t0, 11_000));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.clipboard, Some(held("lost words")));
        // One error (the Problem cue and the journal) and one word to the pop-up, once.
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [Paste::Waiting("firefox".into()), nowhere()]);
        assert!(w.typed.is_empty());
    }

    #[test]
    fn a_paste_nobody_reads_keeps_the_words_on_the_clipboard_and_says_so() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("mine"));
            w.reads = Some(0); // a desk that counts, and the app never asks for the text
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("into the void".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 400));
        assert!(
            fake.0.lock().unwrap().reports.is_empty(),
            "still within the time an app gets"
        );
        t.tick(ms(t0, 900));
        t.tick(ms(t0, 2_000));
        let w = fake.0.lock().unwrap();
        // Kept for the person, not marked sensitive.
        assert_eq!(w.clipboard, Some(held("into the void")));
        assert!(!w.sensitive);
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [nowhere()]);
        drop(w);
        assert!(!t.owes());
    }

    #[test]
    fn a_paste_to_the_desktop_is_read_by_nobody_and_says_so_like_any_lost_paste() {
        // Nothing has focus (a window with no id): the key may still reach a layer-shell input
        // such as a launcher's, so it is sent, and the missing read is what tells.
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("", "");
            w.clipboard = Some(held("mine"));
            w.reads = Some(0);
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("to the desktop".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 2_000));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.clipboard, Some(held("to the desktop")));
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [nowhere()]);
        drop(w);
        assert!(!t.owes());
    }

    #[test]
    fn a_paste_the_app_reads_leaves_the_words_on_the_clipboard() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("mine"));
            w.reads = Some(0);
            w.reads_on_paste = true;
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("taken".into(), t0);
        for at in [0, 300, 2_100] {
            t.tick(ms(t0, at));
        }
        let w = fake.0.lock().unwrap();
        assert_eq!(w.typed, ["taken"]);
        assert_eq!(
            w.clipboard,
            Some(held("taken")),
            "no old clipboard comes back"
        );
        assert!(w.reports.is_empty());
        assert!(w.pastes.is_empty());
    }

    #[test]
    fn rescued_words_stay_through_the_next_yap_until_it_pastes_its_own() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("a", "firefox");
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "foot");
        t.end("lost words".into(), t0);
        t.tick(ms(t0, 10_000));
        // A new yap in the first window: its words replace the rescued ones, nothing is restored.
        fake.0.lock().unwrap().focus = win("a", "firefox");
        t.begin();
        t.end("next".into(), ms(t0, 10_500));
        t.tick(ms(t0, 10_500));
        t.tick(ms(t0, 12_600));
        assert_eq!(fake.0.lock().unwrap().clipboard, Some(held("next")));
    }

    #[test]
    fn without_a_compositor_whatever_has_focus_gets_the_words() {
        let (fake, t0) = (Fake::default(), Instant::now());
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin(); // focused() is None
        t.end("anywhere".into(), t0);
        t.tick(ms(t0, 0));
        assert_eq!(fake.0.lock().unwrap().typed, ["anywhere"]);
    }

    #[test]
    fn the_start_window_guard_can_be_turned_off() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("a", "firefox");
        let cfg = TypingConfig {
            only_start_window: false,
            ..TypingConfig::default()
        };
        let mut t = typist(&fake, cfg, t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "firefox");
        t.end("x".into(), t0);
        t.tick(ms(t0, 0));
        assert_eq!(fake.0.lock().unwrap().typed, ["x"]);
    }

    #[test]
    fn a_failed_paste_keeps_the_words_on_the_clipboard() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.fail_paste = true;
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.end("send this".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 900));
        let w = fake.0.lock().unwrap();
        assert!(w.typed.is_empty());
        assert_eq!(w.clipboard, Some(held("send this")));
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [Paste::Unpasted(not_typed("Not typed", true))]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn words_that_are_not_typed_say_why_and_where_they_are() {
        for (refused, no_clipboard, say) in [
            (None, false, "Not typed. It's on your clipboard."),
            (
                Some("Not allowed to type"),
                false,
                "Not allowed to type. It's on your clipboard.",
            ),
            // Nobody is sent to a clipboard that has nothing.
            (None, true, "wl-copy is missing. Nothing was typed."),
        ] {
            let (fake, t0) = (Fake::default(), Instant::now());
            {
                let mut w = fake.0.lock().unwrap();
                w.fail_paste = true;
                w.refused = refused;
                w.no_clipboard = no_clipboard;
            }
            let mut t = typist(&fake, TypingConfig::default(), t0);
            t.begin();
            t.end("send this".into(), t0);
            t.tick(ms(t0, 0));
            let pastes = fake.0.lock().unwrap().pastes.clone();
            assert_eq!(pastes, [Paste::Unpasted(say.into())]);
        }
        let say = "Went nowhere! It's on your clipboard.";
        assert_eq!(not_typed(NOWHERE, true), say);
    }

    #[test]
    fn the_typist_owes_until_the_text_is_typed_and_its_paste_judged() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.reads = Some(0); // a desk that counts: the verdict on the paste is owed
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        assert!(!t.owes());
        t.end("hello".into(), t0);
        assert!(t.owes());
        t.tick(ms(t0, 0));
        assert!(t.owes()); // pasted, and an app can still be reading it
        t.tick(ms(t0, 2_100));
        assert!(!t.owes());
        assert_eq!(fake.0.lock().unwrap().clipboard, Some(held("hello")));
    }
}
