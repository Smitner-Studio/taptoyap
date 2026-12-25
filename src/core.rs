//! The core: the one thread that owns the yap loop and the state.
//!
//! Everything reaches it as a message on one channel (a control command, an audio chunk, a
//! capture failure), so there is no lock and no select: states cannot interleave. It runs for
//! the life of the process; if it ends (a panic included) the process must exit non-zero, which
//! is why `spawn` hands back its `JoinHandle`. The config, the engine and capture factory and the
//! sink are handed in at spawn (`Parts`); the pop-up and tray watch the `Bus`; everything else
//! calls the `Handle`.
//!
//! Time is counted in audio received (samples), not the clock, so elapsed and the quiet
//! timeout are exact and a test needs no sleeps beyond its own stub's pacing. The `phrase` module
//! judges every chunk here, on this thread: what is speech, and how long the yap has been quiet.

use crate::capture::{Capture, CaptureGuard, length};
use crate::config::Config;
use crate::control::{Command, Reply, Status};
use crate::event::{Bus, Event, State};
use crate::phrase::{Phrases, Spans};
use crate::tap::{Missed, Tap};
use crate::tidy::Tidy;
use crate::transcribe::{self, Engine, Reading, Transcriber};
use crate::typing::Sink;
use crate::{Error, Result};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long a yap waits for its first word: a person taps, and then thinks.
const FIRST_WORD: Duration = Duration::from_secs(10);
/// A yap nobody ends was forgotten, and holds the microphone and 4 MB more a minute: with `quiet_end` off it ends
/// after this long without speech, and with any setting, for a television can hold it open, at `LONGEST_YAP`.
const FORGOTTEN: Duration = Duration::from_secs(10 * 60);
const LONGEST_YAP: Duration = Duration::from_secs(60 * 60);

/// How much audio after the first sound the phrase judge is told is not speech when the clicks
/// are on: the listening click plays there, so it is never heard as words or as the yap going on.
/// Longer than that click (`ui::sounds` checks) and the player's start-up.
pub const CLICK_GUARD: Duration = Duration::from_millis(300);
/// No audio for this long mid-yap is a stalled microphone; at the start the limit is longer.
const STALL: Duration = Duration::from_secs(2);
const STALL_AT_START: Duration = Duration::from_secs(5);
const STALL_CHECK: Duration = Duration::from_millis(500);
/// What the person reads when nothing nearer to the cause said it plainer.
const NO_MICROPHONE: &str = "Can't open the microphone";
const NO_ENGINE: &str = "The speech engine did not start";
const NO_SOUND: &str = "No sound came from the microphone";
/// How a yap without words ends when nothing failed.
pub const UNHEARD: &str = "I heard no words";
const TOO_SHORT: &str = "Too short to hear";
/// What a press of the person's own key is told while the app is off.
const OFF: &str = "It's off. The lemon switches it on";
/// What comes this soon after a yap began, by whatever trigger, still belongs to the gesture that began it
/// and does not end it: a third press of the key, a tap told twice. It counts from the beginning and not
/// from the last press, so nobody who drums on the key holds the yap open; and from when the taps were made, not
/// when the core came to them, since a whole yap can queue up behind a long final reading. The one exception is the mute of an
/// earbud whose own microphone records (`AudioTx::end`): macOS holds the app muted from then on, and a yap that
/// went on would hear nothing, with no sign of it.
pub const GESTURE: Duration = Duration::from_millis(300);
/// An earbud's tap that ends a yap younger than this is logged: it is somebody's short "okay", or one tap
/// that arrived twice.
const YOUNG: Duration = Duration::from_secs(1);

/// What asked for a yap to begin or end, as the log names it.
#[derive(Clone, Copy)]
enum By {
    Key,
    Earbud,
    /// A menu, a bind or a script.
    Toggle,
}

impl std::fmt::Display for By {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            By::Key => "a tap of the key",
            By::Earbud => "a tap of the earbud",
            By::Toggle => "a toggle",
        })
    }
}

enum Msg {
    /// With when it was asked.
    Control(Command, Instant, Sender<Reply>),
    /// The settings window listens (true) or stops (false), see `Handle::hear`.
    Hear(bool),
    Audio {
        yap: u64,
        samples: Vec<f32>,
    },
    CaptureFailed {
        yap: u64,
        error: Error,
    },
    EndYap {
        yap: u64,
    },
}

/// How a capture hands audio to the core. Cloneable into the capture thread; `send` returns
/// false once the core is gone, the signal to stop.
#[derive(Clone)]
pub struct AudioTx {
    tx: Sender<Msg>,
    yap: u64,
}

impl AudioTx {
    pub fn send(&self, samples: Vec<f32>) -> bool {
        self.tx
            .send(Msg::Audio {
                yap: self.yap,
                samples,
            })
            .is_ok()
    }

    /// The device was tapped: the yap it records for ends, at once and however young (`GESTURE`). One that is over,
    /// or listening for the settings window, is left alone, so this never starts anything.
    pub fn end(&self) {
        let _ = self.tx.send(Msg::EndYap { yap: self.yap });
    }

    /// The device died mid-yap: the core reports it and ends the yap.
    pub fn fail(&self, error: Error) {
        let _ = self.tx.send(Msg::CaptureFailed {
            yap: self.yap,
            error,
        });
    }
}

/// Builds the engine and the capture a config asks for. Called at spawn and again at a yap
/// boundary after a reload changed something it reads (`needs_rebuild`).
pub type Build = Box<dyn Fn(&Config) -> Result<(Box<dyn Engine>, Box<dyn Capture>)> + Send>;

/// What the loop runs on. `load` is what `reload` re-reads (the config file, in the app).
pub struct Parts {
    pub config: Config,
    pub load: Box<dyn Fn() -> Result<Config> + Send>,
    pub build: Build,
    pub sink: Box<dyn Sink>,
}

/// The way in, from any thread. Cloneable.
///
/// `send` and its wrappers block until the core answers (at most the time a yap that is ending
/// takes to be read and tidied): never call them on a UI thread. A click handler uses `post`.
#[derive(Clone)]
pub struct Handle {
    tx: Sender<Msg>,
}

impl Handle {
    pub fn send(&self, cmd: Command) -> Reply {
        let (rtx, rrx) = channel();
        if self
            .tx
            .send(Msg::Control(cmd, Instant::now(), rtx))
            .is_err()
        {
            return Reply::Err("core stopped".into());
        }
        rrx.recv()
            .unwrap_or_else(|_| Reply::Err("core stopped".into()))
    }

    /// Fire and forget, for UI click handlers: the outcome arrives on the event stream.
    pub fn post(&self, cmd: Command) {
        let (rtx, _) = channel();
        let _ = self.tx.send(Msg::Control(cmd, Instant::now(), rtx));
    }

    /// Start a yap, or end the one running. Ignored while off.
    pub fn toggle(&self) -> Reply {
        self.send(Command::Toggle)
    }
    pub fn status(&self) -> Reply {
        self.send(Command::Status)
    }

    /// Open the microphone for the settings window to watch (true), or close it (false). Nothing
    /// is typed and nothing is kept: the level, the talking and the preview words arrive on the
    /// event stream as in a yap, with no state change and no listening click. Refused while
    /// a yap runs or the app is off, and ended by any command that starts or ends a yap. Fire and
    /// forget: asking to stop when not listening does nothing.
    pub fn hear(&self, on: bool) {
        let _ = self.tx.send(Msg::Hear(on));
    }
}

struct Yap {
    id: u64,
    guard: Option<Box<dyn CaptureGuard>>,
    /// What is typed, and what the pop-up shows before that.
    phrases: Phrases,
    shown: Phrases,
    /// All of it, for the engine: 4 MB a minute. While `hearing`, only what the pop-up can still show.
    sound: Vec<f32>,
    /// How much audio there was when the judge first heard words.
    first_word: Option<usize>,
    /// The power of the chunks in which the judge heard the speaker, and how many: for the log.
    loud: (f64, u32),
    /// When audio last arrived (wall clock: a stall is the one thing audio time cannot show).
    last_audio: Instant,
    /// When the tap that began it was made, which can be before the core could begin it.
    asked: Instant,
    /// Listening for the settings window: no state change, no click, no text, and no end of its
    /// own in the quiet.
    hearing: bool,
}

impl Yap {
    fn push(&mut self, samples: &[f32], click: bool) {
        if self.hearing {
            let old = self.sound.len() - self.shown.loose();
            self.sound.drain(..old);
        }
        self.sound.extend_from_slice(samples);
        self.phrases.push(samples, click);
        self.shown.push(samples, click);
    }
}

struct Core {
    parts_load: Box<dyn Fn() -> Result<Config> + Send>,
    build: Build,
    sink: Box<dyn Sink>,
    /// `None` while a rebuild is under way or failed: yaps are refused, `rebuild` stays set.
    transcriber: Option<Transcriber>,
    capture: Box<dyn Capture>,
    cfg: Arc<Config>,
    tidy: Option<Tidy>,
    rebuild: bool,
    bus: Bus,
    tx: Sender<Msg>,
    state: State,
    next_yap: u64,
    yap: Option<Yap>,
    tap: Tap,
    missed: Missed,
    /// When the last yap that ended by itself was through: whatever was asked before that was meant for it.
    by_itself: Option<Instant>,
    /// When the tap that ended the last yap was made.
    ended: Option<Instant>,
}

/// Start the core thread. The state begins `Idle` (armed). The `JoinHandle` ends only if the
/// core panics: the caller exits non-zero then.
pub fn spawn(parts: Parts, bus: Bus) -> Result<(Handle, JoinHandle<()>)> {
    let (engine, capture) = (parts.build)(&parts.config).map_err(|e| e.say(NO_ENGINE))?;
    let (tx, rx) = channel();
    let core = Core {
        tidy: Tidy::new(&parts.config),
        cfg: Arc::new(parts.config),
        parts_load: parts.load,
        build: parts.build,
        sink: parts.sink,
        transcriber: Some(Transcriber::new(engine)),
        capture,
        rebuild: false,
        bus,
        tx: tx.clone(),
        state: State::Idle,
        next_yap: 0,
        yap: None,
        tap: Tap::default(),
        missed: Missed::default(),
        by_itself: None,
        ended: None,
    };
    core.bus.publish(Event::State(State::Idle));
    let join = std::thread::spawn(move || core.run(rx));
    Ok((Handle { tx }, join))
}

impl Core {
    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            // Only a running yap can stall, so with none the core sleeps until a message.
            let msg = if self.yap.is_some() {
                rx.recv_timeout(STALL_CHECK)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            let msg = match msg {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => {
                    self.check_stall();
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                Msg::Control(cmd, asked, reply) => {
                    let r = self.control(cmd, asked);
                    let _ = reply.send(r);
                }
                Msg::Hear(true) => {
                    if self.yap.is_none()
                        && self.state == State::Idle
                        && let Err(e) = self.begin(true, Instant::now())
                    {
                        self.refused(&e);
                    }
                }
                Msg::Hear(false) => self.end_hearing(),
                Msg::Audio { yap, samples } => self.audio(yap, &samples),
                Msg::EndYap { yap } => {
                    if self.yap.as_ref().is_some_and(|y| y.id == yap && !y.hearing) {
                        self.ended = Some(Instant::now());
                        self.end();
                    }
                }
                Msg::CaptureFailed { yap, error } => {
                    if self.yap.as_ref().is_some_and(|y| y.id == yap) {
                        self.stop(error);
                    }
                }
            }
        }
    }

    /// A capture that goes quiet (a suspended source, a Bluetooth dropout) ends the yap with an
    /// error; before the first chunk the earbud may still be switching to call mode, so it gets
    /// longer.
    fn check_stall(&mut self) {
        let Some(yap) = self.yap.as_ref() else { return };
        let limit = if yap.shown.pushed() == 0 {
            STALL_AT_START
        } else {
            STALL
        };
        if yap.last_audio.elapsed() >= limit {
            let secs = limit.as_secs();
            let error = Error::new(format!("no audio from the microphone for {secs} s"));
            self.stop(error.say("The microphone is silent"));
        }
    }

    /// The capture failed. The yap that is running ends as itself: a yap by `end_yap`, listening by
    /// `end_hearing`.
    fn stop(&mut self, error: Error) {
        let error = error.say(NO_MICROPHONE);
        self.error(format!("capture: {error}"));
        // Told before the final reading, which can take seconds.
        self.failed(&error);
        if self.yap.as_ref().is_some_and(|y| y.hearing) {
            self.end_hearing();
        } else {
            self.end_yap(State::Idle);
        }
    }

    /// No yap began.
    fn refused(&self, error: &Error) {
        self.error(error.to_string());
        self.failed(error);
    }

    /// Tell the person, whatever it was and on every system.
    fn failed(&self, error: &Error) {
        self.bus.publish(Event::Failed(error.plain().into()));
    }

    fn control(&mut self, cmd: Command, asked: Instant) -> Reply {
        if cmd == Command::Off {
            self.end_hearing();
        }
        if !matches!(
            cmd,
            Command::Status
                | Command::Toggle
                | Command::Earbud
                | Command::Reload
                | Command::Settings
                | Command::SettingsToggle
                | Command::TapDown(_)
                | Command::TapUp(_)
                | Command::TapCancel
        ) {
            self.sink.triggered();
        }
        match (cmd, self.state) {
            (Command::Status, _) => {}
            (Command::Settings | Command::SettingsToggle, _) => self.bus.publish(Event::Settings {
                toggle: cmd == Command::SettingsToggle,
            }),
            (Command::TapCancel, _) => {
                self.tap.cancel();
                self.missed.cancel();
            }
            // The binds are always installed; `trigger.super_double_tap` is what makes them count.
            (Command::TapDown(_) | Command::TapUp(_), _) if !self.cfg.trigger.super_double_tap => {}
            // A down can complete a pair too: an up that arrived before it was waiting.
            (Command::TapDown(ms) | Command::TapUp(ms), state) => {
                let listening = state == State::Listening;
                let toggle = match cmd {
                    Command::TapDown(_) => {
                        self.missed.down(ms);
                        self.tap.down(ms, listening)
                    }
                    _ => {
                        let toggle = self.tap.up(ms, listening);
                        let why = self.missed.up(ms, toggle, listening);
                        // Elsewhere each event is a process of its own, and they arrive in any order.
                        if let Some(why) = why.filter(|_| cfg!(target_os = "macos")) {
                            eprintln!("taptoyap: {why}");
                        }
                        toggle
                    }
                };
                if toggle {
                    return self.toggle(By::Key, asked);
                }
            }
            (Command::Reload, _) => {
                if let Err(e) = self.reload() {
                    self.error(e.to_string());
                    return Reply::Err(e.to_string());
                }
            }
            (Command::Toggle, _) => return self.toggle(By::Toggle, asked),
            (Command::Earbud, _) => return self.toggle(By::Earbud, asked),
            (Command::On, State::Off) => self.set(State::Idle),
            (Command::On, _) => {}
            (Command::Off, State::Listening) => {
                self.end_yap(State::Off);
            }
            (Command::Off, State::Idle) => self.set(State::Off),
            (Command::Off, _) => {}
        }
        Reply::Ok(self.status())
    }

    /// Start a yap, or end the one running if it did not only just begin. Ignored while off, which only a key of
    /// the person's own is told: two taps on Super can come by chance.
    fn toggle(&mut self, by: By, asked: Instant) -> Reply {
        self.end_hearing();
        self.sink.triggered();
        match self.state {
            State::Off if matches!(by, By::Toggle) => self.bus.publish(Event::Unheard(OFF)),
            State::Idle if self.told_again(by, asked) || self.meant_to_end(by, asked) => {}
            State::Idle => {
                if let Err(e) = self.begin(false, asked) {
                    self.refused(&e);
                    return Reply::Err(e.to_string());
                }
            }
            State::Listening if self.ends(by, asked) => {
                self.ended = Some(asked);
                self.end();
            }
            _ => {}
        }
        Reply::Ok(self.status())
    }

    /// Whether this is the earbud's tap that ended the last yap, told once more: macOS can bring one tap several
    /// times, and an even number of them must not open the microphone again. A key, a menu and a script are
    /// told once.
    fn told_again(&self, by: By, asked: Instant) -> bool {
        let since = self.ended.map(|at| asked.saturating_duration_since(at));
        let again = matches!(by, By::Earbud) && since.is_some_and(same_gesture);
        if again {
            eprintln!(
                "taptoyap: a tap of the earbud began no yap: it came with the one that ended the last"
            );
        }
        again
    }

    /// Whether this came while a yap that had ended by itself was still being read: who asked did not see that it was
    /// over and meant to end it. Behind a yap that a tap ended, it is for the next one.
    fn meant_to_end(&self, by: By, asked: Instant) -> bool {
        let meant = self.by_itself.is_some_and(|through| asked < through);
        if meant {
            eprintln!(
                "taptoyap: {by} began no yap: it came while the last, which had ended by itself, was being read"
            );
        }
        meant
    }

    /// Whether what `by` asked ends the running yap. If not, the log says so: the person sees only that
    /// the pop-up stays.
    fn ends(&self, by: By, asked: Instant) -> bool {
        let Some(yap) = &self.yap else {
            return true;
        };
        let since = asked.saturating_duration_since(yap.asked);
        if same_gesture(since) {
            eprintln!(
                "taptoyap: {by} did not end the yap: it came {} ms after the beginning, {} is the least",
                since.as_millis(),
                GESTURE.as_millis()
            );
            return false;
        }
        if let By::Earbud = by
            && since < YOUNG
        {
            let words = if yap.phrases.spoke() {
                "with"
            } else {
                "without"
            };
            eprintln!(
                "taptoyap: a tap of the earbud ended a yap {} ms after its beginning, {words} words in it",
                since.as_millis()
            );
        }
        true
    }

    /// Quiet settings, the tidy-up and the typing mode apply now; a change `Build` can read (see
    /// `needs_rebuild`) is rebuilt now, or at the next yap when one is running.
    fn reload(&mut self) -> Result<()> {
        let new = (self.parts_load)()?;
        if needs_rebuild(&self.cfg, &new) {
            self.rebuild = true;
        }
        self.tidy = Tidy::new(&new);
        self.cfg = Arc::new(new);
        self.bus.publish(Event::Config(self.cfg.clone()));
        // A model takes seconds to load, and the person taps and speaks the moment they are ready:
        // load it now, while nobody is speaking, unless a yap is running (it waits for its end).
        if self.yap.is_none() {
            self.rebuilt()?;
        }
        Ok(())
    }

    /// Build the engine and capture again if a reload asked for it. A failed build leaves nothing
    /// built and the request standing, so the next yap tries again.
    fn rebuilt(&mut self) -> Result<()> {
        if self.rebuild {
            // Free the old engine (a model) and capture (a device) before building the new ones.
            self.transcriber = None;
            self.capture = Box::new(Unavailable);
            let (engine, capture) = (self.build)(&self.cfg)?;
            self.transcriber = Some(Transcriber::new(engine));
            self.capture = capture;
            self.rebuild = false;
        }
        Ok(())
    }

    fn status(&self) -> Status {
        Status {
            state: self.state,
            elapsed: self
                .yap
                .as_ref()
                .map_or(Duration::ZERO, |y| length(y.shown.pushed())),
            engine: self
                .transcriber
                .as_ref()
                .map_or("unavailable", Transcriber::name)
                .to_string(),
            words: self.cfg.words.len(),
            skipped: self.cfg.words_skipped.len(),
            first_skip: self.cfg.words_skipped.first().cloned(),
            earbud: cfg!(target_os = "macos")
                && self.cfg.trigger.bluetooth_tap
                && self.state != State::Off,
        }
    }

    fn set(&mut self, state: State) {
        self.state = state;
        self.bus.publish(Event::State(state));
    }

    fn error(&self, msg: String) {
        self.bus.publish(Event::Error(msg));
    }

    /// A yap begins, or with `hearing` the settings window starts listening (see `Handle::hear`).
    fn begin(&mut self, hearing: bool, asked: Instant) -> Result<()> {
        self.rebuilt().map_err(|e| e.say(NO_ENGINE))?;
        if self.transcriber.is_none() {
            return Err(Error::new("engine: not built").say(NO_ENGINE));
        }
        let id = self.next_yap;
        self.next_yap += 1;
        let tx = AudioTx {
            tx: self.tx.clone(),
            yap: id,
        };
        let guard = self.capture.start(tx).map_err(|e| e.say(NO_MICROPHONE))?;
        self.yap = Some(Yap {
            id,
            guard: Some(guard),
            phrases: Phrases::default(),
            shown: Phrases::shown(),
            sound: Vec::new(),
            first_word: None,
            loud: (0.0, 0),
            last_audio: Instant::now(),
            asked,
            hearing,
        });
        if !hearing {
            // In this order: the pop-up opens on the state, and by then the last yap's words are pasted.
            self.sink.begin(&self.cfg.typing);
            self.set(State::Listening);
        }
        Ok(())
    }

    fn audio(&mut self, id: u64, samples: &[f32]) {
        let Some(yap) = self.yap.as_mut().filter(|y| y.id == id) else {
            return; // a late chunk from a yap that already ended
        };
        let level = rms(samples);
        // A capture hands over nothing until the device really delivers sound, so the first
        // chunk is the first sound.
        let first_sound = yap.shown.pushed() == 0;
        let total = yap.shown.pushed() + samples.len();
        yap.last_audio = Instant::now();
        // The listening click sounds just after the first sound: the phrase judge is told to take
        // it as no speech, so it reads neither as words nor as the end of the quiet, but it is
        // still kept, so no first word is lost.
        let click = self.cfg.sounds.clicks && !yap.hearing && length(total) <= CLICK_GUARD;
        yap.push(samples, click);
        let (quiet, spoke) = (yap.phrases.quiet(), yap.phrases.spoke());
        if spoke {
            yap.first_word.get_or_insert(total);
        }
        let talking = yap.phrases.chunk_talking(samples.len());
        if talking {
            yap.loud = (yap.loud.0 + f64::from(level).powi(2), yap.loud.1 + 1);
        }
        let hearing = yap.hearing;
        // The listening click plays on this, and nothing listens to a person who is only looking.
        if first_sound && !hearing {
            self.bus.publish(Event::CaptureStarted);
        }
        self.bus.publish(Event::Level(level));
        self.bus.publish(Event::Elapsed(length(total)));
        if talking {
            self.bus.publish(Event::Talking);
        }
        let words = match (self.yap.as_ref(), self.transcriber.as_mut()) {
            (Some(yap), Some(t)) => {
                if !hearing {
                    t.read_ahead(&yap.phrases, &yap.sound);
                }
                t.feed(&yap.shown, &yap.sound)
            }
            _ => Default::default(),
        };
        if !words.sure.is_empty() || !words.tentative.is_empty() {
            self.bus.publish(Event::Words(words));
        }
        let set = self.cfg.audio.quiet_end.secs();
        let set = set.map(Duration::from_secs_f32);
        if !hearing && over(set, spoke, quiet, length(total)) {
            self.end();
            self.by_itself = Some(Instant::now());
        }
    }

    /// Stop listening for the settings window: the microphone closes, the engine forgets the
    /// preview (reading nothing, so nothing leaves the machine), and the state stays as it is.
    fn end_hearing(&mut self) {
        if !self.yap.as_ref().is_some_and(|y| y.hearing) {
            return;
        }
        self.yap = None;
        if let Some(t) = self.transcriber.as_mut() {
            t.finish(Vec::new(), Spans::default());
        }
        self.rebuild |= self.transcriber.as_ref().is_some_and(Transcriber::died);
    }

    /// End the yap, and say so when there was nothing in it. If no sound came, a yap younger than `STALL` was
    /// over before its microphone had opened; in a longer one something is wrong with the microphone. Not for
    /// `Off`: whoever switches the app off asked for no words.
    fn end(&mut self) {
        let yap = self.yap.as_ref();
        let sound = yap.is_some_and(|y| y.shown.pushed() > 0);
        // Without a sound this is still the time the yap began.
        let short = yap.is_some_and(|y| y.last_audio.elapsed() < STALL);
        if self.end_yap(State::Idle) {
            return;
        }
        if sound {
            self.bus.publish(Event::Unheard(UNHEARD));
        } else if short {
            self.bus.publish(Event::Unheard(TOO_SHORT));
        } else {
            let error = Error::new("the yap ended before any sound came from the microphone");
            self.error(format!("capture: {error}"));
            self.failed(&error.say(NO_SOUND));
        }
    }

    /// Stop capture, have the engine read the whole yap, tidy it, hand it to the sink once and
    /// settle in `after`. A part of the reading that failed is reported and its words are the
    /// preview's (the transcriber's doing); a tidy-up failure keeps the words as heard.
    /// False when no words came of it and nothing was reported either.
    fn end_yap(&mut self, after: State) -> bool {
        let ended = Instant::now();
        let (quiet, first, loud) = self.yap.as_ref().map_or((Duration::ZERO, None, None), |y| {
            (y.phrases.quiet(), y.first_word, loudness(y.loud))
        });
        let loud = loud.map_or(String::new(), |db| format!(", speech at {db:.0} dBFS"));
        let first = first.map_or("no words heard".to_string(), |samples| {
            format!("first words by {:.1} s", length(samples).as_secs_f32())
        });
        self.set(State::Finishing);
        if let Some(y) = self.yap.as_mut() {
            y.guard = None; // the microphone closes now, not after the engine's reading
        }
        let Reading {
            text: heard,
            problem,
            times,
        } = match (self.yap.as_mut(), self.transcriber.as_mut()) {
            (Some(yap), Some(t)) => {
                let sound = std::mem::take(&mut yap.sound);
                t.finish(sound, yap.phrases.ended())
            }
            _ => Reading::default(),
        };
        let told = problem.is_some() || !heard.is_empty();
        if let Some(p) = problem {
            self.error(format!("engine: {p}"));
            self.failed(&p);
        }
        // A model that took its thread down is loaded again for the next yap.
        self.rebuild |= self.transcriber.as_ref().is_some_and(Transcriber::died);
        if self.yap.take().is_some() && !heard.is_empty() {
            let tidied = self.tidy.as_ref().map(|t| t.run(&heard));
            let text = match tidied {
                Some(Ok(text)) => text,
                Some(Err(e)) => {
                    self.error(format!("tidy: {e}"));
                    heard
                }
                None => heard,
            };
            self.sink.end(&text);
        }
        // Three seconds of quiet before the end of a yap that was ended by hand: its tap was lost.
        let (quiet, text) = (quiet.as_secs_f32(), ended.elapsed().as_millis());
        eprintln!(
            "taptoyap: a yap ended after {quiet:.1} s of quiet, {first}{loud}: {times}, done {text} ms after the end"
        );
        self.set(after);
        told
    }
}

/// Whether what comes `since` a yap began still belongs to what began it.
fn same_gesture(since: Duration) -> bool {
    since < GESTURE
}

/// Whether a yap `total` long, `quiet` since its last words, ends by itself; `set` is `quiet_end`, none for off.
fn over(set: Option<Duration>, spoke: bool, quiet: Duration, total: Duration) -> bool {
    quiet >= set.map_or(FORGOTTEN, |set| patience(set, spoke)) || total >= LONGEST_YAP
}

/// How long a yap may be quiet: `set` once somebody has spoken, and before that at least
/// `FIRST_WORD`, since people tap and then think.
fn patience(set: Duration, spoke: bool) -> Duration {
    if spoke { set } else { set.max(FIRST_WORD) }
}

/// Whether the engine and capture built for `old` are not the ones `new` asks for (the tidy-up is
/// rebuilt on every reload).
fn needs_rebuild(old: &Config, new: &Config) -> bool {
    transcribe::changed(old, new) || old.audio.source != new.audio.source
}

/// Stands in for the capture while a rebuild is under way or failed: every use is an error.
struct Unavailable;

impl Capture for Unavailable {
    fn start(&mut self, _: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        Err(Error::new("capture: not built"))
    }
}

/// The mean level in dBFS of `n` chunks with this much power together; none for no chunk.
fn loudness((power, n): (f64, u32)) -> Option<f64> {
    (n > 0).then(|| 10.0 * (power / f64::from(n)).max(1e-12).log10())
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt().min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_third_press_belongs_to_the_double_tap_and_a_quick_second_tap_ends_the_yap() {
        let ms = Duration::from_millis;
        // The yaps this is for ended 110 to 210 ms after they began.
        for late in [0, 110, 150, 210] {
            assert!(same_gesture(ms(late)), "{late} ms");
        }
        for late in [300, 350, 800] {
            assert!(!same_gesture(ms(late)), "{late} ms");
        }
    }

    #[test]
    fn the_first_word_may_take_ten_seconds_and_a_longer_setting_stays() {
        let secs = Duration::from_secs;
        assert_eq!(patience(secs(3), false), secs(10));
        assert_eq!(patience(secs(12), false), secs(12));
        assert_eq!(patience(secs(3), true), secs(3));
    }

    #[test]
    fn a_forgotten_yap_ends_after_ten_quiet_minutes_or_an_hour_in_all() {
        let min = |m: u64| Duration::from_secs(60 * m);
        // Off: a word within ten minutes keeps it open, until the hour.
        assert!(!over(None, true, min(9), min(59)));
        assert!(over(None, true, min(10), min(10)));
        assert!(over(None, false, min(10), min(10)));
        assert!(over(None, true, min(0), min(60)));
        // Three seconds: a television holds it open, until the hour.
        let set = Some(Duration::from_secs(3));
        assert!(!over(set, true, min(0), min(59)));
        assert!(over(set, true, min(0), min(60)));
    }

    #[test]
    fn the_log_says_how_loud_the_speech_was_in_dbfs() {
        assert_eq!(loudness((0.0, 0)), None);
        assert!((loudness((0.03, 3)).unwrap() + 20.0).abs() < 1e-9);
    }

    #[test]
    fn hear_me_keeps_no_sound_but_what_the_pop_up_can_still_show_and_a_yap_keeps_all() {
        for hearing in [true, false] {
            let mut yap = Yap {
                id: 0,
                guard: None,
                phrases: Phrases::default(),
                shown: Phrases::shown(),
                sound: Vec::new(),
                first_word: None,
                loud: (0.0, 0),
                last_audio: Instant::now(),
                asked: Instant::now(),
                hearing,
            };
            // A minute of a second of speech and a second of quiet in turn, told apart by where it was said.
            let said = |i: usize| [0.14, 0.001][i / 16_000 % 2] * (i as f32 * 0.3).sin();
            let all: Vec<f32> = (0..60 * 16_000).map(said).collect();
            let mut told = 0;
            for chunk in all.chunks(320) {
                yap.push(chunk, false);
                let gone = yap.shown.pushed() - yap.sound.len();
                assert_eq!(yap.sound, all[gone..yap.shown.pushed()]);
                let sealed = yap.shown.sealed()[told..].iter().cloned();
                for span in sealed.chain(yap.shown.open()) {
                    assert!(span.start >= gone, "a phrase whose sound is gone");
                }
                told = yap.shown.sealed().len();
                assert!(!hearing || yap.sound.len() <= 9 * 16_000);
            }
            assert!(told > 20);
            assert!(hearing || yap.sound.len() == all.len());
        }
    }
}
