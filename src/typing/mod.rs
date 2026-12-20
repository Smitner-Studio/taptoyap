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
//! - Enter: when Enter ended the yap in the window it began in, Return is pressed after the text,
//!   in the window the text went to and nowhere else. An Enter pressed in another window is that
//!   window's own.
//! - Modifiers: a paste waits 250 ms after the last trigger, so a Super still
//!   held from the double tap cannot turn the paste into Super+Ctrl+V. Release itself cannot be
//!   read (no keyboard access, by design); the compositor bind fires on release, and the
//!   trigger reaches the core right after it.
//! - Start window: with `only_start_window` on a compositor that tells (Hyprland, Sway), the text
//!   lands only while the window the yap started in has focus, and waits otherwise, which the
//!   pop-up says (`Paste::Waiting`). Text still waiting 10 s after the yap ended goes to the
//!   clipboard, with an error and `Paste::Unpasted`.
//! - Clipboard: the words stay on it after the paste, whether or not the paste landed, so a miss
//!   is one Ctrl+V away. The clipboard as it was before is not kept or put back.
//! - Owing: the typist owes the person the text, its Enter and the verdict on its paste until each
//!   is done or given up; `TypingSink::settle` waits for that, so quitting cannot cut a paste
//!   short.

mod desk;
mod serve;

pub use desk::WaylandDesk;

use crate::Result;
use crate::config::{PasteKey, TypingConfig};
use crate::event::{Bus, Event, Paste};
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
    /// yap (a reload before it is already in).
    fn begin(&mut self, _typing: &TypingConfig) {}
    /// Enter ended the running yap, just before `end`: the message the text belongs to is sent
    /// after it, if the Enter was pressed where the yap began (the one that reached the app
    /// first already sent whatever was in that window).
    fn sent(&mut self) {}
    /// The yap is over: `text` is all of it, never empty.
    fn end(&mut self, text: &str);
}

/// The yap's text to stdout, one line.
pub struct StdoutSink;

impl Sink for StdoutSink {
    fn end(&mut self, text: &str) {
        println!("{text}");
    }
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
    /// Send Return to `window` (the id `focused` reported) when known.
    fn enter(&mut self, window: Option<&str>) -> Result<()>;
}

const AFTER_TRIGGER: Duration = Duration::from_millis(250);
/// How long the app gets to take a paste before the next key (Enter) follows it.
const SETTLE: Duration = Duration::from_millis(250);
/// An app can take this long to ask for the clipboard after the paste key; none asked within it
/// and the paste went nowhere.
const READ_WITHIN: Duration = Duration::from_secs(2);
const END_GRACE: Duration = Duration::from_secs(10);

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
    "studio.smitner.dropdown",
];

/// The name a person knows an app by, from its window class: the last dotted part
/// (`org.mozilla.firefox` is `firefox`).
fn app_name(class: &str) -> &str {
    class.rsplit('.').next().unwrap_or(class)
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
    /// Enter ended the yap in the start window: Return follows the text.
    sent: bool,
    /// The yap's text, until it is pasted.
    text: Option<String>,
    /// Return is still owed (until pressed or given up), to the window the text went to.
    enter: bool,
    enter_in: Option<String>,
    /// No key before this: the trigger's modifiers, then the settle after the paste.
    ready_at: Instant,
    /// The yap ended at this time; the text, the Enter and the verdict on the paste are still owed.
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
            sent: false,
            text: None,
            enter: false,
            enter_in: None,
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
        self.sent = false;
        self.start = self.desk.focused().filter(|w| !w.id.is_empty());
    }

    /// Enter ended the yap. It counts only where it was pressed in the start window: the bind is
    /// global, and an Enter in another window already did its work there.
    pub fn sent(&mut self) {
        self.sent = match &self.start {
            Some(s) => self.desk.focused().is_some_and(|w| w.id == s.id),
            None => true,
        };
    }

    /// The yap is over and this is all of it.
    pub fn end(&mut self, text: String, now: Instant) {
        let text = text.trim().to_string();
        if !text.is_empty() {
            self.text = Some(text);
            self.enter = self.sent;
        }
        self.sent = false;
        self.ended = Some(now);
    }

    /// Whether anything is still owed: the text, its Enter, the verdict on its paste. Each ends
    /// within `END_GRACE` plus `READ_WITHIN` of the yap's end.
    pub fn owes(&self) -> bool {
        self.text.is_some() || self.enter || self.ended.is_some()
    }

    /// Type what can be typed, give up on what waited too long, judge the paste when due.
    pub fn tick(&mut self, now: Instant) {
        self.judge(now);
        if (self.text.is_some() || self.enter) && now >= self.ready_at {
            let cur = self.desk.focused();
            if self.text.is_some() {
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
            } else if self.landing.is_none()
                && self
                    .enter_in
                    .as_deref()
                    .is_none_or(|id| cur.as_ref().is_some_and(|w| w.id == id))
            {
                self.press_enter(cur.as_ref());
            }
        }
        let Some(ended) = self.ended else { return };
        if self.text.is_some() || self.enter {
            if now >= ended + END_GRACE {
                self.give_up();
            }
        } else if self.landing.is_none() {
            self.ended = None;
        }
    }

    /// A paste is taken in when a program reads the text after the key went out. None within
    /// `READ_WITHIN` and the pop-up says it went nowhere, with the Problem cue; no Enter follows.
    /// The words are on the clipboard either way.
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
            (self.report)("typing: the paste went nowhere; the words wait on the clipboard".into());
            self.enter = false;
            self.rescue(&l.text);
            (self.paste)(Paste::Unpasted);
        }
    }

    fn land(&mut self, text: String, cur: Option<&Window>, now: Instant) {
        let shift = match self.key {
            PasteKey::Auto => cur.is_some_and(|w| is_terminal(&w.class, &self.terminals)),
            PasteKey::CtrlV => false,
            PasteKey::CtrlShiftV => true,
        };
        let mut before = None;
        let sent = self.desk.offer(&text).and_then(|()| {
            before = self.desk.reads();
            self.desk.paste(shift, cur.map(|w| w.id.as_str()))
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
                self.enter_in = cur.map(|w| w.id.clone());
                self.ready_at = self.ready_at.max(now + SETTLE);
            }
            Err(e) => {
                (self.report)(format!("typing: {e}"));
                self.enter = false; // nothing was typed: sending the message would send nothing
                self.rescue(&text);
                self.waiting = false;
                (self.paste)(Paste::Unpasted);
            }
        }
    }

    fn press_enter(&mut self, cur: Option<&Window>) {
        self.enter = false;
        if let Err(e) = self.desk.enter(cur.map(|w| w.id.as_str())) {
            (self.report)(format!("typing: {e}"));
        }
    }

    /// Put words the window did not take on the clipboard for the person to paste. Not marked
    /// sensitive: they are the person's to keep, and history may show them.
    fn rescue(&mut self, text: &str) {
        if let Err(e) = self.desk.set(text, false) {
            (self.report)(format!("typing: {e}"));
        }
    }

    /// Text that never found its window goes to the clipboard, with an error, and its Enter is
    /// dropped: Enter is never pressed in another window.
    fn give_up(&mut self) {
        self.enter = false;
        if let Some(text) = self.text.take() {
            (self.report)("typing: these words did not land; they wait on the clipboard".into());
            self.rescue(&text);
            self.waiting = false;
            (self.paste)(Paste::Unpasted);
        }
    }
}

enum Msg {
    Triggered(Instant),
    Begin(TypingConfig),
    Sent,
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
        let (sink, worker) = Self::spawn(WaylandDesk::default(), report, paste);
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
                    Ok(Msg::Begin(c)) => {
                        typist.apply(&c);
                        typist.begin();
                    }
                    Ok(Msg::Sent) => typist.sent(),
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
        let _ = self.tx.send(Msg::Begin(typing.clone()));
    }

    fn sent(&mut self) {
        let _ = self.tx.send(Msg::Sent);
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
        /// What the focused app received, in order: pasted text, and `<Return>` for Enter.
        typed: Vec<String>,
        keys: Vec<bool>,
        /// The window each Enter was sent to.
        entered_in: Vec<Option<String>>,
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
        /// The desk panics when asked for the focused window.
        panic_on_focus: bool,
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
            w.sensitive = sensitive;
            w.clipboard = Some(text.to_string());
            Ok(())
        }
        fn paste(&mut self, shift: bool, _window: Option<&str>) -> Result<()> {
            let mut w = self.0.lock().unwrap();
            if w.fail_paste {
                return Err(crate::Error::new("no paste"));
            }
            let Some(text) = w.clipboard.clone() else {
                panic!("pasted an empty clipboard");
            };
            w.typed.push(text);
            w.keys.push(shift);
            if w.reads_on_paste {
                w.reads = w.reads.map(|n| n + 1);
            }
            Ok(())
        }
        fn reads(&mut self) -> Option<u32> {
            self.0.lock().unwrap().reads
        }
        fn enter(&mut self, window: Option<&str>) -> Result<()> {
            let mut w = self.0.lock().unwrap();
            w.typed.push("<Return>".into());
            w.entered_in.push(window.map(String::from));
            Ok(())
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
        let cfg = TypingConfig {
            terminals: vec!["Studio.Dropdown".into()],
            ..TypingConfig::default()
        };
        for (class, shift) in [("studio.dropdown", true), ("firefox", false)] {
            let fake = Fake::default();
            fake.0.lock().unwrap().focus = win("w", class);
            let mut t = typist(&fake, cfg.clone(), t0);
            t.begin();
            t.end("ls".into(), ms(t0, 0));
            t.tick(ms(t0, 0));
            assert_eq!(fake.0.lock().unwrap().keys, [shift], "{class}");
        }
    }

    #[test]
    fn the_config_handed_over_at_begin_is_the_one_the_yap_pastes_with() {
        let fake = Fake::default();
        fake.0.lock().unwrap().focus = win("a", "firefox");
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
        let start = Instant::now();
        while fake.0.lock().unwrap().typed.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5), "never pasted");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fake.0.lock().unwrap().keys, [true]);
    }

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

    #[test]
    fn an_app_is_named_by_the_last_part_of_its_class() {
        assert_eq!(app_name("org.mozilla.firefox"), "firefox");
        assert_eq!(app_name("foot"), "foot");
        assert_eq!(app_name(""), "");
    }

    #[test]
    fn text_that_never_finds_its_window_ends_on_the_clipboard_without_its_enter() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("mine"));
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "foot");
        t.sent();
        t.end("lost words".into(), t0);
        t.tick(ms(t0, 9_000));
        assert!(fake.0.lock().unwrap().reports.is_empty());
        t.tick(ms(t0, 10_000));
        // The window comes back too late: nothing is typed and no Enter is pressed.
        fake.0.lock().unwrap().focus = win("a", "firefox");
        t.tick(ms(t0, 11_000));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.clipboard, Some(held("lost words")));
        // One error (the Problem cue and the journal) and one word to the pop-up, once.
        assert_eq!(w.reports.len(), 1);
        assert_eq!(
            w.pastes,
            [Paste::Waiting("firefox".into()), Paste::Unpasted]
        );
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
        t.sent();
        t.end("into the void".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 400));
        {
            let w = fake.0.lock().unwrap();
            assert!(w.reports.is_empty(), "still within the time an app gets");
            assert!(!w.typed.contains(&"<Return>".to_string()));
        }
        t.tick(ms(t0, 900));
        t.tick(ms(t0, 2_000));
        let w = fake.0.lock().unwrap();
        // Kept for the person, not marked sensitive, no Enter.
        assert_eq!(w.clipboard, Some(held("into the void")));
        assert!(!w.sensitive);
        assert!(!w.typed.contains(&"<Return>".to_string()));
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [Paste::Unpasted]);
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
        t.sent();
        t.end("to the desktop".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 2_000));
        let w = fake.0.lock().unwrap();
        assert!(!w.typed.contains(&"<Return>".to_string()));
        assert_eq!(w.clipboard, Some(held("to the desktop")));
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [Paste::Unpasted]);
        drop(w);
        assert!(!t.owes());
    }

    #[test]
    fn a_paste_the_app_reads_leaves_the_words_on_the_clipboard_and_presses_enter() {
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
        t.sent();
        t.end("taken".into(), t0);
        for at in [0, 300, 2_100] {
            t.tick(ms(t0, at));
        }
        let w = fake.0.lock().unwrap();
        assert_eq!(w.typed, ["taken", "<Return>"]);
        assert_eq!(
            w.clipboard,
            Some(held("taken")),
            "no old clipboard comes back"
        );
        assert!(w.reports.is_empty());
        assert!(w.pastes.is_empty());
    }

    #[test]
    fn enter_follows_the_text_in_the_start_window() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.clipboard = Some(held("mine"));
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.sent();
        t.end("send this".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 100)); // the app is still taking the paste
        assert_eq!(fake.0.lock().unwrap().typed, ["send this"]);
        t.tick(ms(t0, 250));
        t.tick(ms(t0, 2_100));
        let w = fake.0.lock().unwrap();
        assert_eq!(w.typed, ["send this", "<Return>"]);
        assert_eq!(w.entered_in, [Some("a".to_string())]);
        assert_eq!(w.clipboard, Some(held("send this")));
        assert!(w.reports.is_empty());
    }

    #[test]
    fn return_goes_only_to_the_window_the_paste_went_to_guard_or_not() {
        for only_start_window in [true, false] {
            let (fake, t0) = (Fake::default(), Instant::now());
            fake.0.lock().unwrap().focus = win("a", "firefox");
            let cfg = TypingConfig {
                only_start_window,
                ..TypingConfig::default()
            };
            let mut t = typist(&fake, cfg, t0);
            t.begin();
            t.sent();
            t.end("send this".into(), t0);
            t.tick(ms(t0, 0));
            fake.0.lock().unwrap().focus = win("b", "foot"); // focus moves after the paste
            t.tick(ms(t0, 300));
            t.tick(ms(t0, 10_000));
            assert_eq!(fake.0.lock().unwrap().typed, ["send this"]);
            fake.0.lock().unwrap().focus = win("a", "firefox");
            t.tick(ms(t0, 11_000));
            assert_eq!(fake.0.lock().unwrap().typed, ["send this"]);
        }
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
    fn an_enter_pressed_in_another_window_is_not_ours() {
        let (fake, t0) = (Fake::default(), Instant::now());
        fake.0.lock().unwrap().focus = win("a", "firefox");
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        fake.0.lock().unwrap().focus = win("b", "foot");
        t.sent(); // Enter was pressed in b, while the yap began in a
        fake.0.lock().unwrap().focus = win("a", "firefox");
        t.end("hello".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 2_100));
        assert_eq!(fake.0.lock().unwrap().typed, ["hello"]);
        assert!(!t.owes());
    }

    #[test]
    fn a_failed_paste_presses_no_return_and_keeps_the_words_on_the_clipboard() {
        let (fake, t0) = (Fake::default(), Instant::now());
        {
            let mut w = fake.0.lock().unwrap();
            w.focus = win("a", "firefox");
            w.fail_paste = true;
        }
        let mut t = typist(&fake, TypingConfig::default(), t0);
        t.begin();
        t.sent();
        t.end("send this".into(), t0);
        t.tick(ms(t0, 0));
        t.tick(ms(t0, 900));
        let w = fake.0.lock().unwrap();
        assert!(w.typed.is_empty());
        assert_eq!(w.clipboard, Some(held("send this")));
        assert_eq!(w.reports.len(), 1);
        assert_eq!(w.pastes, [Paste::Unpasted]);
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
