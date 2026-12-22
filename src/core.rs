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

use crate::Result;
use crate::capture::{Capture, CaptureGuard, SAMPLE_RATE};
use crate::config::{Config, EngineKind};
use crate::control::{Command, Reply, Status};
use crate::event::{Bus, Event, State};
use crate::phrase::Phrases;
use crate::tap::Tap;
use crate::tidy::Tidy;
use crate::transcribe::{Engine, Reading, Transcriber};
use crate::typing::Sink;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How much audio after the first sound the phrase judge is told is not speech when the clicks
/// are on: the listening click plays there, so it is never heard as words or as the yap going on.
/// Longer than that click (`ui::sounds` checks) and the player's start-up.
pub const CLICK_GUARD: Duration = Duration::from_millis(300);
/// No audio for this long mid-yap is a stalled microphone; at the start the limit is longer.
const STALL: Duration = Duration::from_secs(2);
const STALL_AT_START: Duration = Duration::from_secs(5);
const STALL_CHECK: Duration = Duration::from_millis(500);

enum Msg {
    Control(Command, Sender<Reply>),
    /// The settings window listens (true) or stops (false), see `Handle::hear`.
    Hear(bool),
    Audio {
        yap: u64,
        samples: Vec<f32>,
    },
    CaptureFailed {
        yap: u64,
        error: String,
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

    /// The device was tapped: the yap it records for ends. One that is over, or listening for the
    /// settings window, is left alone, so this never starts anything.
    pub fn end(&self) {
        let _ = self.tx.send(Msg::EndYap { yap: self.yap });
    }

    /// The device died mid-yap: the core reports it and ends the yap.
    pub fn fail(&self, error: impl Into<String>) {
        let _ = self.tx.send(Msg::CaptureFailed {
            yap: self.yap,
            error: error.into(),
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
        if self.tx.send(Msg::Control(cmd, rtx)).is_err() {
            return Reply::Err("core stopped".into());
        }
        rrx.recv()
            .unwrap_or_else(|_| Reply::Err("core stopped".into()))
    }

    /// Fire and forget, for UI click handlers: the outcome arrives on the event stream.
    pub fn post(&self, cmd: Command) {
        let (rtx, _) = channel();
        let _ = self.tx.send(Msg::Control(cmd, rtx));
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
    samples: u64,
    /// What is typed, and what the pop-up shows before that.
    phrases: Phrases,
    shown: Phrases,
    /// When audio last arrived (wall clock: a stall is the one thing audio time cannot show).
    last_audio: Instant,
    /// Listening for the settings window: no state change, no click, no text, and no end of its
    /// own in the quiet.
    hearing: bool,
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
}

/// Start the core thread. The state begins `Idle` (armed). The `JoinHandle` ends only if the
/// core panics: the caller exits non-zero then.
pub fn spawn(parts: Parts, bus: Bus) -> Result<(Handle, JoinHandle<()>)> {
    let (engine, capture) = (parts.build)(&parts.config)?;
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
                Msg::Control(cmd, reply) => {
                    let r = self.control(cmd);
                    let _ = reply.send(r);
                }
                Msg::Hear(true) => {
                    if self.yap.is_none()
                        && self.state == State::Idle
                        && let Err(e) = self.begin(true)
                    {
                        self.error(e.to_string());
                    }
                }
                Msg::Hear(false) => self.end_hearing(),
                Msg::Audio { yap, samples } => self.audio(yap, &samples),
                Msg::EndYap { yap } => {
                    if self.yap.as_ref().is_some_and(|y| y.id == yap && !y.hearing) {
                        self.end_yap(State::Idle);
                    }
                }
                Msg::CaptureFailed { yap, error } => {
                    if self.yap.as_ref().is_some_and(|y| y.id == yap) {
                        self.error(format!("capture: {error}"));
                        self.stop();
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
        let limit = if yap.samples > 0 {
            STALL
        } else {
            STALL_AT_START
        };
        if yap.last_audio.elapsed() >= limit {
            self.error(format!(
                "capture: no audio from the microphone for {} s",
                limit.as_secs()
            ));
            self.stop();
        }
    }

    /// The yap that is running ends as itself: a yap by `end_yap`, listening by `end_hearing`.
    fn stop(&mut self) {
        if self.yap.as_ref().is_some_and(|y| y.hearing) {
            self.end_hearing();
        } else {
            self.end_yap(State::Idle);
        }
    }

    fn control(&mut self, cmd: Command) -> Reply {
        if matches!(cmd, Command::Toggle | Command::Off) {
            self.end_hearing();
        }
        if !matches!(
            cmd,
            Command::Status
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
            (Command::TapCancel, _) => self.tap.cancel(),
            // The binds are always installed; `trigger.super_double_tap` is what makes them count.
            (Command::TapDown(_) | Command::TapUp(_), _) if !self.cfg.trigger.super_double_tap => {}
            // A down can complete a pair too: an up that arrived before it was waiting.
            (Command::TapDown(ms) | Command::TapUp(ms), state) => {
                let listening = state == State::Listening;
                let toggle = match cmd {
                    Command::TapDown(_) => self.tap.down(ms, listening),
                    _ => self.tap.up(ms, listening),
                };
                if toggle {
                    return self.control(Command::Toggle);
                }
            }
            (Command::Reload, _) => {
                if let Err(e) = self.reload() {
                    self.error(e.to_string());
                    return Reply::Err(e.to_string());
                }
            }
            (Command::Toggle, State::Idle) => {
                if let Err(e) = self.begin(false) {
                    self.error(e.to_string());
                    return Reply::Err(e.to_string());
                }
            }
            (Command::Toggle, State::Listening) => self.end_yap(State::Idle),
            (Command::Toggle, _) => {} // off: ignored
            (Command::On, State::Off) => self.set(State::Idle),
            (Command::On, _) => {}
            (Command::Off, State::Listening) => self.end_yap(State::Off),
            (Command::Off, State::Idle) => self.set(State::Off),
            (Command::Off, _) => {}
        }
        Reply::Ok(self.status())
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
                .map_or(Duration::ZERO, |y| elapsed(y.samples)),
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
    fn begin(&mut self, hearing: bool) -> Result<()> {
        self.rebuilt()?;
        if self.transcriber.is_none() {
            return Err(crate::Error::new("engine: not built"));
        }
        let id = self.next_yap;
        self.next_yap += 1;
        let tx = AudioTx {
            tx: self.tx.clone(),
            yap: id,
        };
        let guard = self.capture.start(tx)?;
        self.yap = Some(Yap {
            id,
            guard: Some(guard),
            samples: 0,
            phrases: Phrases::default(),
            shown: Phrases::shown(),
            last_audio: Instant::now(),
            hearing,
        });
        if !hearing {
            self.sink.begin(&self.cfg.typing);
            self.set(State::Listening);
        }
        Ok(())
    }

    fn audio(&mut self, id: u64, samples: &[f32]) {
        let Some(yap) = self.yap.as_mut().filter(|y| y.id == id) else {
            return; // a late chunk from a yap that already ended
        };
        let n = samples.len() as u64;
        let level = rms(samples);
        // A capture hands over nothing until the device really delivers sound, so the first
        // chunk is the first sound.
        let first_sound = yap.samples == 0;
        yap.samples += n;
        yap.last_audio = Instant::now();
        // The listening click sounds just after the first sound: the phrase judge is told to take
        // it as no speech, so it reads neither as words nor as the end of the quiet, but it is
        // still kept, so no first word is lost.
        let guard = if self.cfg.sounds.clicks && !yap.hearing {
            samples_in(CLICK_GUARD)
        } else {
            0
        };
        let click = yap.samples <= guard;
        yap.phrases.push(samples, click);
        yap.shown.push(samples, click);
        let (total, quiet) = (yap.samples, yap.phrases.quiet());
        let talking = yap.phrases.chunk_talking(samples.len());
        let hearing = yap.hearing;
        // The listening click plays on this, and nothing listens to a person who is only looking.
        if first_sound && !hearing {
            self.bus.publish(Event::CaptureStarted);
        }
        self.bus.publish(Event::Level(level));
        self.bus.publish(Event::Elapsed(elapsed(total)));
        if talking {
            self.bus.publish(Event::Talking);
        }
        let words = match (self.yap.as_ref(), self.transcriber.as_mut()) {
            (Some(yap), Some(t)) => t.feed(&yap.shown),
            _ => Default::default(),
        };
        if !words.sure.is_empty() || !words.tentative.is_empty() {
            self.bus.publish(Event::Words(words));
        }
        if !hearing
            && let Some(secs) = self.cfg.audio.quiet_end.secs()
            && quiet >= Duration::from_secs_f32(secs)
        {
            self.end_yap(State::Idle);
        }
    }

    /// Stop listening for the settings window: the microphone closes, the engine forgets the
    /// preview (reading nothing, so nothing leaves the machine), and the state stays as it is.
    fn end_hearing(&mut self) {
        if !self.yap.as_ref().is_some_and(|y| y.hearing) {
            return;
        }
        if let Some(mut yap) = self.yap.take() {
            yap.guard = None;
            yap.phrases = Phrases::default();
            if let Some(t) = self.transcriber.as_mut() {
                t.finish(&mut yap.phrases);
            }
        }
        self.rebuild |= self.transcriber.as_ref().is_some_and(Transcriber::died);
    }

    /// Stop capture, have the engine read the whole yap, tidy it, hand it to the sink once and
    /// settle in `after`. A part of the reading that failed is reported and its words are the
    /// preview's (the transcriber's doing); a tidy-up failure keeps the words as heard.
    fn end_yap(&mut self, after: State) {
        self.set(State::Finishing);
        if let Some(y) = self.yap.as_mut() {
            y.guard = None; // the microphone closes now, not after the engine's reading
        }
        let Reading {
            text: heard,
            problem,
        } = match (self.yap.as_mut(), self.transcriber.as_mut()) {
            (Some(yap), Some(t)) => t.finish(&mut yap.phrases),
            _ => Reading::default(),
        };
        if let Some(p) = problem {
            self.error(format!("engine: {p}"));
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
        self.set(after);
    }
}

fn samples_in(d: Duration) -> u64 {
    d.as_micros() as u64 * u64::from(SAMPLE_RATE) / 1_000_000
}

/// Whether the engine and capture built for `old` are not the ones `new` asks for. Only what
/// `Build` reads counts, and only for the engines that read it: the endpoint's address is the
/// endpoint engine's alone (the tidy-up reads it too, but the tidy-up is rebuilt on every
/// reload), and the studio words reach Whisper and the endpoint engine, not Parakeet.
fn needs_rebuild(old: &Config, new: &Config) -> bool {
    let kind = new.engine.name;
    old.engine != new.engine
        || old.audio.source != new.audio.source
        || (kind == EngineKind::Endpoint && old.endpoint != new.endpoint)
        || (matches!(kind, EngineKind::Whisper | EngineKind::Endpoint) && old.words != new.words)
}

/// Stands in for the capture while a rebuild is under way or failed: every use is an error.
struct Unavailable;

impl Capture for Unavailable {
    fn start(&mut self, _: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        Err(crate::Error::new("capture: not built"))
    }
}

fn elapsed(samples: u64) -> Duration {
    Duration::from_micros(samples * 1_000_000 / u64::from(SAMPLE_RATE))
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt().min(1.0)
}
