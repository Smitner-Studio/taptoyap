//! The transcriber: the worker thread that owns the engine, and what the core needs around it.
//! `feed` never waits on a read. A sealed phrase is read for the pop-up, unless its last guess had the
//! same sound. The open piece is only a guess, which a newer one replaces if it has not started, so the
//! preview never queues behind itself. The final reading goes ahead of both and drops what waits.
//!
//! A read cannot be stopped, so the tap waits for the one it meets. An engine that reads slower than guesses
//! are made would never be free, so it rests between them (`Worker::rest`). What counts is how long its
//! last read took, not which engine it is.

use super::said::measure_refresh;
use super::steady::steady;
use super::{Engine, Reading, Said, Times, Word, Words};
use crate::capture::SAMPLE_RATE;
use crate::phrase::{self, Phrases};
use crate::{Error, Result};
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A guess is made after this much new speech in the open piece.
const GUESS_EVERY: usize = SAMPLE_RATE as usize * 3 / 10;
/// The first guess of a piece waits for this much: a model given less writes what was not said.
const FIRST_GUESS: usize = SAMPLE_RATE as usize * 6 / 10;
/// The final reading takes at most this much audio at once (Whisper's own window is 30 s).
const WINDOW: usize = SAMPLE_RATE as usize * 30;
/// The library cuts a sound longer than this itself, in its quietest place and with no eye for words. A piece without
/// speech can come of it, and for one Cohere writes words nobody said.
const UNCUT: usize = SAMPLE_RATE as usize * 35;
/// A read of a local model is given this long, plus `SLOWEST` times its audio, before it is taken
/// for hung, each read by its own length: a final reading that waits behind a guess is judged only
/// once it runs. The bound is sized to catch a hang, not a slow read: Whisper on a CPU can read
/// slower than real time and must not be cut. A server engine bounds itself
/// (`endpoint.timeout_secs`) and is not timed.
/// The grace is for a whole window: Whisper fills up every sound to 30 s, so its shortest guess costs a full read.
const GRACE: Duration = Duration::from_secs(30);
const SLOWEST: u32 = 3;
/// When a full window's read is given up, and any shorter one's before: `control`'s waits build on it.
pub const LONGEST_READ: Duration = bound(GRACE, WINDOW);
const DIED: &str = "the model thread died or hung";
const NOTHING: &str = "it heard no words in what was said";
/// The whole sound read as nonsense or not at all: the words are of a second choice, or there are none.
const UNSURE: &str = "check the words, not all could be made out";
const UNHEARD: &str = "nothing could be made out";

enum Job {
    Sealed(usize, Vec<f32>),
    /// The open piece so far, and whether the words have paused, so that none is cut off at its end.
    Open(usize, Vec<f32>, bool),
    /// The windows of the final reading, answered in order, and when the yap ended.
    Final(Vec<Vec<f32>>, Instant, Sender<Answer>),
    /// The yap ended with nothing to read: forget what waits, answer nothing.
    Reset,
}

type Answer = (Vec<Result<String>>, Times);

/// What the worker is reading, for the transcriber to judge: a count of reads begun and ended,
/// and when the one running must end by (none between reads).
#[derive(Default)]
struct Progress(Mutex<(u64, Option<Instant>)>);

impl Progress {
    fn begin(&self, deadline: Instant) {
        let mut p = self.0.lock().unwrap();
        *p = (p.0 + 1, Some(deadline));
    }

    fn end(&self) {
        let mut p = self.0.lock().unwrap();
        *p = (p.0 + 1, None);
    }

    fn state(&self) -> (u64, Option<Instant>) {
        *self.0.lock().unwrap()
    }
}

const fn length(samples: usize) -> Duration {
    Duration::from_micros(samples as u64 * 1_000_000 / SAMPLE_RATE as u64)
}

/// How long a read of `samples` may take before it is taken for hung.
const fn bound(grace: Duration, samples: usize) -> Duration {
    grace.saturating_add(length(samples).saturating_mul(SLOWEST))
}

/// What the worker read for the pop-up: the words of phrase `slot`, sure or a guess.
struct Heard {
    slot: usize,
    sure: bool,
    said: Said,
    /// The yap it was read in (`Transcriber::yap`): one that ended since is stale.
    yap: u64,
}

pub struct Transcriber {
    name: String,
    /// False for an engine that reads the yap whole: no preview, one window.
    preview: bool,
    /// See `Engine::whole_sound`.
    whole_sound: bool,
    jobs: Option<Sender<Job>>,
    heard: Receiver<Heard>,
    thread: Option<JoinHandle<()>>,
    /// This yap, until `finish`: phrases handed over, the open piece's length at the last guess and whether
    /// the words had paused then,
    /// and the preview's words per phrase (the fallback of a window that cannot be read).
    sent: usize,
    guessed: (usize, bool),
    previews: Vec<String>,
    died: bool,
    yap: u64,
    grace: Duration,
    progress: Arc<Progress>,
}

impl Transcriber {
    /// Start the worker thread, which owns `engine` until the transcriber is dropped.
    pub fn new(engine: Box<dyn Engine>) -> Transcriber {
        Transcriber::with_grace(engine, GRACE)
    }

    fn with_grace(engine: Box<dyn Engine>, grace: Duration) -> Transcriber {
        let name = engine.name().to_string();
        let preview = !engine.whole_yap();
        let whole_sound = engine.whole_sound();
        let (jobs, job_rx) = channel();
        let (out, heard) = channel();
        let trace = crate::traced();
        let progress = Arc::new(Progress::default());
        let seen = progress.clone();
        let thread = std::thread::spawn(move || {
            Worker {
                engine,
                out,
                trace,
                sealed: VecDeque::new(),
                open: None,
                last: None,
                held: Vec::new(),
                took: Duration::ZERO,
                ended: Instant::now(),
                yap: 0,
                grace,
                progress: seen,
            }
            .run(job_rx);
        });
        Transcriber {
            name,
            preview,
            whole_sound,
            jobs: Some(jobs),
            heard,
            thread: Some(thread),
            sent: 0,
            guessed: (0, false),
            previews: Vec::new(),
            died: false,
            yap: 0,
            grace,
            progress,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Hand the worker what the pop-up's phrase judge has found since the last call, and return the words
    /// it has finished, for the pop-up. A preview that cannot be read shows nothing: the final
    /// reading is what reports a failing engine.
    pub fn feed(&mut self, phrases: &Phrases) -> Words {
        if !self.preview {
            return Words::default();
        }
        let sealed = phrases.sealed();
        for (slot, pcm) in sealed.iter().enumerate().skip(self.sent) {
            let _ = self.send(Job::Sealed(slot, pcm.clone()));
            self.guessed = (0, false);
        }
        self.sent = sealed.len();
        let paused = phrases.paused();
        let (len, told) = self.guessed;
        let due = if paused {
            // What is left of the last word, however short; or the same sound once more, to tell the worker
            // that its last word is whole.
            len + usize::from(told)
        } else {
            FIRST_GUESS.max(len + GUESS_EVERY)
        };
        if let Some(open) = phrases.open()
            && open.len() >= due
        {
            let _ = self.send(Job::Open(sealed.len(), open.to_vec(), paused));
            self.guessed = (open.len(), paused);
        }
        self.collect(sealed.len())
    }

    /// Whether the engine reads the yap's whole sound, which `finish` then needs.
    pub fn whole_sound(&self) -> bool {
        self.whole_sound
    }

    /// The yap ended: read its speech in windows of at most 30 s cut between phrases. An engine that wants
    /// it so reads `sound` instead if there is speech in it (`with_pauses`), and those windows only if that fails. A window that
    /// cannot be read, or a worker that is gone or reads past its bound, gives the whole preview's words
    /// and a problem; such a worker is left behind (never joined) and read from no more. A yap
    /// with no speech reads nothing and waits for nothing, however long the guess in progress is;
    /// so ending "Hear me" does not notice an engine that is already hung, and the next yap with
    /// speech does.
    pub fn finish(&mut self, phrases: &mut Phrases, sound: Vec<f32>) -> Reading {
        let ended = Instant::now();
        let speech = phrases.speech();
        let mut reading = Reading::default();
        // The worker counts a yap at each job that ends one: in step, or it drops the next preview as stale.
        let mut endings = 1;
        if speech.is_empty() {
            self.died = self.send(Job::Reset).is_err();
        } else {
            let cut = || {
                let lens: Vec<usize> = speech.iter().map(Vec::len).collect();
                let spans = windows(&lens, if self.preview { WINDOW } else { usize::MAX });
                spans.into_iter().map(|s| speech[s].concat()).collect()
            };
            let mut failed = None;
            let mut read = if self.whole_sound {
                self.ask(with_pauses(&sound, phrases.places()), ended)
            } else {
                self.ask(cut(), ended)
            };
            if self.whole_sound {
                let mut texts = read.iter().flat_map(|(texts, _)| texts);
                failed = texts.find_map(|t| t.as_ref().err().map(ToString::to_string));
                if failed.is_some() {
                    endings += 1;
                    read = self.ask(cut(), ended);
                }
            }
            self.died = read.is_none();
            // A preview that finished while the final reading waited is still the best fallback.
            self.collect(usize::MAX);
            let (read, times) = read.unzip();
            reading = compose(read, &self.previews);
            reading.times = times.unwrap_or_default();
            if let Some(why) = failed {
                let said = if reading.text.is_empty() {
                    UNHEARD
                } else {
                    UNSURE
                };
                reading.problem = Some(Error::new(format!("{said} ({why})")));
            }
            let plain = if reading.text.is_empty() {
                "Could not make out what was said"
            } else {
                "Check the words: not all was made out"
            };
            reading.problem = reading.problem.map(|p| p.say(plain));
        }
        if self.died {
            // A hung model never ends its thread, and joining it would hang the core in its place.
            self.thread = None;
        }
        (self.sent, self.guessed) = (0, (0, false));
        self.previews.clear();
        self.yap += endings;
        reading
    }

    /// Have the worker read `audio` ahead of any preview; `None` if it died or hangs.
    fn ask(&self, audio: Vec<Vec<f32>>, ended: Instant) -> Option<Answer> {
        let (reply, answer) = channel();
        self.send(Job::Final(audio, ended, reply)).ok()?;
        self.answer(&answer)
    }

    /// The final reading's answer. A local model is taken for hung when the read it is in has run
    /// past its own bound, or when it is idle and the job still has not been taken; a read that
    /// ended and was followed by another is progress, however long the final reading waited
    /// behind it. A server engine is not timed.
    fn answer<T>(&self, answer: &Receiver<T>) -> Option<T> {
        if !self.preview {
            return answer.recv().ok();
        }
        loop {
            let seen = self.progress.state();
            let wait = seen.1.map_or(self.grace, |end| {
                end.saturating_duration_since(Instant::now())
            });
            match answer.recv_timeout(wait) {
                Ok(read) => return Some(read),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) if self.progress.state() == seen => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// The worker thread is gone (the model panicked): this transcriber reads nothing more.
    pub fn died(&self) -> bool {
        self.died
    }

    fn send(&self, job: Job) -> Result<()> {
        match &self.jobs {
            Some(jobs) if jobs.send(job).is_ok() => Ok(()),
            _ => Err(Error::new(DIED)),
        }
    }

    /// Take what the worker has read: keep it as the phrase's preview and return the pop-up's
    /// words. `open` is the slot of the piece still being spoken; a guess for one sealed is stale.
    fn collect(&mut self, open: usize) -> Words {
        let mut words = Words::default();
        while let Ok(Heard {
            slot,
            sure,
            said,
            yap,
        }) = self.heard.try_recv()
        {
            if yap != self.yap {
                continue;
            }
            if self.previews.len() <= slot {
                self.previews.resize(slot + 1, String::new());
            }
            self.previews[slot] = said.text;
            if sure {
                words.sure.extend(said.words);
                // The pause is over, so the guess for what follows starts empty.
                words.tentative.clear();
            } else if slot == open {
                words.tentative = said.words;
            }
        }
        words
    }
}

/// The windows' text. If one failed (`read` is `None` when the worker did), the preview's words stand
/// in for the whole yap: its phrases are not the final reading's (`Phrases::shown`). A yap whose speech reads as
/// no words at all is a problem: the final reading is the authority and nothing is typed, but it must
/// not end as if all were well.
fn compose(read: Option<Vec<Result<String>>>, previews: &[String]) -> Reading {
    let mut reading = Reading::default();
    let read = read.unwrap_or_else(|| vec![Err(Error::new(DIED))]);
    let texts: Result<Vec<String>> = read.into_iter().collect();
    let words = match &texts {
        Ok(texts) => texts,
        Err(e) => {
            reading.problem = Some(e.clone());
            previews
        }
    };
    for part in words {
        append(&mut reading.text, part);
    }
    if reading.text.is_empty() {
        reading.problem.get_or_insert_with(|| Error::new(NOTHING));
    }
    reading
}

fn append(text: &mut String, words: &str) {
    if !text.is_empty() && !words.is_empty() {
        text.push(' ');
    }
    text.push_str(words);
}

/// The phrases (by length in samples) grouped into readings of at most `max` samples, as ranges of
/// phrase indexes: each cut is between two phrases (a pause), never inside one. A phrase longer
/// than `max` is a reading of its own.
fn windows(lens: &[usize], max: usize) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut size = 0;
    for (i, len) in lens.iter().enumerate() {
        match out.last_mut() {
            Some(span) if size + len <= max => {
                span.end = i + 1;
                size += len;
            }
            _ => {
                out.push(i..i + 1);
                size = *len;
            }
        }
    }
    out
}

/// All of `sound`, its quiet too, for the judge can miss a soft word there, in pieces of at most `UNCUT`, each with one of the
/// phrases at least, which lie at `speech` (8 s long at most). Of a pause only what does not fit into a piece together
/// with the phrase before it is left out, from its middle: that begins at 27 s.
fn with_pauses(sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
    if sound.len() <= UNCUT {
        return vec![sound.to_vec()];
    }
    if speech.is_empty() {
        return Vec::new();
    }
    let mut from = 0;
    let nexts = speech[1..].iter().map(|phrase| phrase.start);
    let units = speech.iter().zip(nexts.chain([sound.len()]));
    let units = units.map(|(phrase, next)| {
        let (mut unit, pause) = (sound[from..next].to_vec(), next - phrase.end);
        let over = unit.len().saturating_sub(UNCUT);
        let before = over.min(phrase.start - from); // the quiet before the first phrase goes first
        let over = over - before;
        let middle = phrase.end - from + (pause - over) / 2;
        unit.drain(middle..middle + over);
        unit.drain(..before);
        from = next;
        (unit, pause)
    });
    halved(&units.collect::<Vec<_>>())
}

/// Phrases, each with the pause behind it and that one's length, in one piece if they fit, else cut in two at the
/// longest pause around the middle, and so on. Not filled up to the limit one by one: the last could be a mere word then,
/// and Cohere writes "Thank you." after such a one.
fn halved(units: &[(Vec<f32>, usize)]) -> Vec<Vec<f32>> {
    let len: usize = units.iter().map(|(sound, _)| sound.len()).sum();
    let mut at = 0;
    let cut = |(i, (sound, pause)): (usize, &(Vec<f32>, usize))| {
        at += sound.len();
        (i + 1, at.abs_diff(len / 2), *pause)
    };
    let cuts: Vec<_> = units.iter().enumerate().map(cut).collect();
    let cuts = &cuts[..units.len() - 1];
    let near = cuts.iter().filter(|(_, off, _)| *off <= len / 4);
    let longest = near.max_by_key(|(_, _, pause)| *pause);
    let all = units.iter().flat_map(|(sound, _)| sound);
    match longest.or_else(|| cuts.iter().min_by_key(|(_, off, _)| *off)) {
        Some(&(i, ..)) if len > UNCUT => [halved(&units[..i]), halved(&units[i..])].concat(),
        _ => vec![all.copied().collect()],
    }
}

/// Dropped on a reload: the thread ends and the model is freed before the next loads. A read still
/// running is waited for until its own bound, then the thread is left behind, as `finish` leaves
/// one it took for hung: joining it would hang the core in its place.
impl Drop for Transcriber {
    fn drop(&mut self) {
        drop(self.jobs.take());
        let Some(thread) = self.thread.take() else {
            return;
        };
        while !thread.is_finished() {
            if self
                .progress
                .state()
                .1
                .is_some_and(|end| Instant::now() >= end)
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = thread.join();
    }
}

struct Worker {
    engine: Box<dyn Engine>,
    out: Sender<Heard>,
    /// TAPTOYAP_TRACE: each reading's place, length, peak and words on stderr.
    trace: bool,
    sealed: VecDeque<(usize, Vec<f32>)>,
    open: Option<(usize, Vec<f32>, bool)>,
    /// The previous guess, for the loudness of the words a model does not time, and to stand for the
    /// phrase, or for the guess of a pause, that has the same sound.
    last: Option<Last>,
    /// Phrases read while a guess for what was said after them waits: both are shown at once, or the
    /// words since the cut would leave the line and come back.
    held: Vec<Heard>,
    /// How long the last read for the pop-up took, and when it ended.
    took: Duration,
    ended: Instant,
    /// The yaps whose end this worker has taken: what it reads and says belongs to this one.
    yap: u64,
    grace: Duration,
    progress: Arc<Progress>,
}

/// What the last guess was: of which piece, how much audio it had, its words, and those shown for it.
struct Last {
    slot: usize,
    len: usize,
    said: Said,
    shown: Vec<Word>,
}

impl Worker {
    fn run(mut self, jobs: Receiver<Job>) {
        loop {
            if self.sealed.is_empty() && self.open.is_none() {
                match jobs.recv() {
                    Ok(job) => self.take(job),
                    Err(_) => return,
                }
            }
            for job in jobs.try_iter() {
                self.take(job);
            }
            if let Some(rest) = self.rest() {
                match jobs.recv_timeout(rest) {
                    Ok(job) => self.take(job),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }
            let (slot, sure, pcm, paused) = if let Some((slot, pcm)) = self.sealed.pop_front() {
                self.tell(); // a slow engine reads phrase after phrase and no guess for long
                (slot, true, pcm, true)
            } else if let Some((slot, pcm, paused)) = self.open.take() {
                (slot, false, pcm, paused)
            } else {
                continue;
            };
            let read = match self.known(slot, pcm.len()).map(|l| l.said.clone()) {
                Some(said) => Ok(said),
                None => self
                    .hear(&pcm, if sure { "phrase" } else { "guess" })
                    .map(|mut said| {
                        self.measure(slot, &pcm, &mut said);
                        said
                    }),
            };
            // A read that fails shows nothing: the phrase is read again at the end.
            if let Ok(mut said) = read {
                if !sure {
                    let last = self.last.take().filter(|l| l.slot == slot);
                    let (before, shown) =
                        last.map_or_else(Default::default, |l| (l.said.words, l.shown));
                    // A slow engine's second guess would bring the last word seconds later.
                    let whole = paused || self.slow();
                    let shown = steady(&shown, &before, &said.words, whole);
                    let words = shown.clone();
                    self.last = Some(Last {
                        slot,
                        len: pcm.len(),
                        said: said.clone(),
                        shown,
                    });
                    said.words = words;
                }
                if self.trace {
                    eprintln!("trace words {}", said.brief());
                }
                self.held.push(Heard {
                    slot,
                    sure,
                    said,
                    yap: self.yap,
                });
            }
            if self.open.is_none() {
                self.tell();
            }
        }
    }

    /// The last guess, if it had this very sound.
    fn known(&self, slot: usize, len: usize) -> Option<&Last> {
        let last = self.last.as_ref();
        last.filter(|l| (l.slot, l.len) == (slot, len))
    }

    /// Whether the engine reads slower than guesses are made.
    fn slow(&self) -> bool {
        self.took > length(GUESS_EVERY)
    }

    /// How long a slow engine still leaves the guess that waits: after a read it rests for as long as that took, or
    /// guesses alone would keep it busy. A finished phrase does not wait for this, nor the guess it is shown
    /// together with, nor one whose sound has been read.
    fn rest(&self) -> Option<Duration> {
        let (slot, pcm, _) = self.open.as_ref()?;
        let at_once =
            self.sealed.len() + self.held.len() > 0 || self.known(*slot, pcm.len()).is_some();
        if at_once || !self.slow() {
            return None;
        }
        self.took.checked_sub(self.ended.elapsed())
    }

    fn tell(&mut self) {
        for heard in self.held.drain(..) {
            let _ = self.out.send(heard);
        }
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Sealed(slot, pcm) => {
                self.sealed.push_back((slot, pcm));
                self.open = None; // the piece it was a guess for is this phrase now
            }
            Job::Open(slot, pcm, paused) => self.open = Some((slot, pcm, paused)),
            Job::Reset => {
                self.held.clear();
                self.sealed.clear();
                self.open = None;
                self.last = None;
                self.yap += 1;
            }
            Job::Final(windows, ended, reply) => {
                self.tell(); // the best there is if the final reading fails
                self.sealed.clear();
                self.open = None;
                self.last = None;
                self.yap += 1;
                let begun = Instant::now();
                let mut times = Times {
                    sound: length(windows.iter().map(Vec::len).sum()),
                    wait: begun - ended,
                    ..Default::default()
                };
                let mut read = Vec::new();
                for window in &windows {
                    read.push(self.read(window, "final"));
                    let (encode, decode) = self.engine.spent();
                    times.encode += encode;
                    times.decode += decode;
                }
                times.read = begun.elapsed();
                let _ = reply.send((read, times));
            }
        }
    }

    /// Each word's loudness: over its own span where the model timed the words, else per refresh,
    /// from the audio that came in since this piece was last read.
    fn measure(&self, slot: usize, pcm: &[f32], said: &mut Said) {
        if said.timed() {
            said.measure(pcm);
            return;
        }
        let last = self.last.as_ref();
        let (since, kept) = last
            .filter(|l| l.slot == slot && l.len <= pcm.len())
            .map_or((0, Vec::new()), |l| {
                (l.len, l.said.words.iter().map(|w| w.level).collect())
            });
        measure_refresh(&mut said.words, pcm, since, &kept);
    }

    /// Every call into the engine goes through here: it is inside the hang bound for `len`
    /// samples of audio, which is how the transcriber tells a slow read from a hung one. A call
    /// made any other way would be taken for hung after the grace (`GRACE`), whatever its length.
    fn timed<R>(&mut self, len: usize, call: impl FnOnce(&mut dyn Engine) -> R) -> R {
        self.progress.begin(Instant::now() + bound(self.grace, len));
        let out = call(self.engine.as_mut());
        self.progress.end();
        out
    }

    fn read(&mut self, pcm: &[f32], place: &str) -> Result<String> {
        let text = self.timed(pcm.len(), |engine| engine.read(pcm));
        self.trace(pcm, place, &text.as_ref());
        text
    }

    fn hear(&mut self, pcm: &[f32], place: &str) -> Result<Said> {
        let begun = Instant::now();
        let said = self.timed(pcm.len(), |engine| engine.hear(pcm));
        (self.took, self.ended) = (begun.elapsed(), Instant::now());
        self.trace(pcm, place, &said.as_ref().map(|s| &s.text));
        said
    }

    fn trace(&self, pcm: &[f32], place: &str, text: &dyn std::fmt::Debug) {
        if self.trace {
            let secs = pcm.len() as f32 / SAMPLE_RATE as f32;
            let frame = SAMPLE_RATE as usize / 50;
            let peak = pcm.chunks(frame).map(phrase::db).fold(f32::MIN, f32::max);
            eprintln!("trace {place} {secs:.2} s, peak {peak:.0} dBFS -> {text:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// The longest a test waits for a thread that is not meant to be stuck.
    const CEILING: Duration = Duration::from_secs(20);

    /// An engine that holds each read until the test lets it go, and says what it was asked.
    struct Held {
        seen: Arc<Mutex<Vec<usize>>>,
        release: Receiver<()>,
    }

    impl Engine for Held {
        fn name(&self) -> &str {
            "held"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            self.seen.lock().unwrap().push(audio.len());
            self.release.recv().map_err(|_| Error::new("released"))?;
            Ok(audio.len().to_string())
        }
    }

    /// A model that takes a read and never gives it back (a GPU driver stall).
    struct Stuck(Arc<AtomicBool>);

    impl Engine for Stuck {
        fn name(&self) -> &str {
            "stuck"
        }
        fn read(&mut self, _: &[f32]) -> Result<String> {
            self.0.store(true, Ordering::Relaxed);
            loop {
                std::thread::park();
            }
        }
    }

    fn wait_for_reads(seen: &Mutex<Vec<usize>>, n: usize) {
        let start = Instant::now();
        while seen.lock().unwrap().len() < n {
            assert!(start.elapsed() < CEILING, "the worker never read {n} times");
            std::thread::yield_now();
        }
    }

    #[test]
    fn a_transcriber_whose_model_hangs_is_dropped_without_waiting_for_it() {
        let started = Arc::new(AtomicBool::new(false));
        let t =
            Transcriber::with_grace(Box::new(Stuck(started.clone())), Duration::from_millis(200));
        t.send(Job::Open(0, vec![0.0; 1600], true)).unwrap();
        let begun = Instant::now();
        while !started.load(Ordering::Relaxed) {
            assert!(begun.elapsed() < CEILING, "the worker never read");
            std::thread::yield_now();
        }
        // A reload frees the engine and loads the next: it must not wait for a model that never ends.
        let (done, back) = channel();
        std::thread::spawn(move || {
            drop(t);
            let _ = done.send(());
        });
        back.recv_timeout(CEILING)
            .expect("dropping the transcriber waits for a hung model for ever");
    }

    #[test]
    fn a_window_that_reads_empty_types_nothing_and_is_a_problem_whatever_the_previews_said() {
        let previews = ["Okay.".to_string(), "there".to_string()];
        let reading = compose(Some(vec![Ok(String::new())]), &previews);
        assert_eq!(reading.text, "");
        assert!(reading.problem.is_some_and(|p| p.0.contains("no words")));
        // One window with words is all that is typed; an empty one beside it is not a problem.
        let reading = compose(Some(vec![Ok(String::new()), Ok("hi".into())]), &previews);
        assert_eq!((reading.text.as_str(), reading.problem), ("hi", None));
        // A window that failed gives the preview's words.
        let failed = Some(vec![Ok("hi".into()), Err(Error::new("out of memory"))]);
        let reading = compose(failed, &previews);
        assert_eq!(reading.text, "Okay. there");
        assert!(reading.problem.is_some_and(|p| p.0.contains("memory")));
        let reading = compose(None, &previews);
        assert_eq!(reading.text, "Okay. there");
        assert!(reading.problem.is_some_and(|p| p.0.contains("died")));
    }

    #[test]
    fn a_guess_never_queues_behind_a_guess() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::new(Box::new(engine));
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // Three more guesses while the first is being read: only the newest is read after it.
        for len in [2000, 3000, 4000] {
            t.send(Job::Open(0, vec![0.0; len], true)).unwrap();
        }
        release.send(()).unwrap();
        wait_for_reads(&seen, 2);
        release.send(()).unwrap();
        // The final reading is the last job: nothing is still waiting when it has come back.
        let (reply, answer) = channel();
        t.send(Job::Final(Vec::new(), Instant::now(), reply))
            .unwrap();
        answer.recv_timeout(CEILING).unwrap();
        assert_eq!(*seen.lock().unwrap(), [1000, 4000]);
        assert_eq!(
            t.collect(0).tentative,
            [crate::transcribe::Word::plain("4000")],
            "the newest guess is the one shown"
        );
    }

    #[test]
    fn a_phrase_whose_last_guess_had_the_same_sound_is_not_read_again() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::new(Box::new(engine));
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Sealed(0, vec![0.0; 1000])).unwrap();
        // Another phrase of the same length, and one that went on after its guess, are read.
        t.send(Job::Sealed(1, vec![0.0; 1000])).unwrap();
        t.send(Job::Sealed(2, vec![0.0; 2000])).unwrap();
        wait_for_reads(&seen, 3);
        let (reply, answer) = channel();
        t.send(Job::Final(Vec::new(), Instant::now(), reply))
            .unwrap();
        answer.recv_timeout(CEILING).unwrap();
        assert_eq!(*seen.lock().unwrap(), [1000, 1000, 2000]);
        let sure: Vec<String> = t.collect(3).sure.into_iter().map(|w| w.text).collect();
        assert_eq!(sure, ["1000", "1000", "2000"]);
    }

    /// Reads for so long, and says what it was asked.
    struct Takes(Duration, Arc<Mutex<Vec<usize>>>);

    impl Engine for Takes {
        fn name(&self) -> &str {
            "takes"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            self.1.lock().unwrap().push(audio.len());
            std::thread::sleep(self.0);
            Ok("one two".into())
        }
    }

    /// A worker whose last read has just ended and took this long.
    fn after_a_read_of(took: Duration, engine: Takes) -> (Worker, Receiver<Heard>) {
        let (out, heard) = channel();
        let worker = Worker {
            engine: Box::new(engine),
            out,
            trace: false,
            sealed: VecDeque::new(),
            open: None,
            last: None,
            held: Vec::new(),
            took,
            ended: Instant::now(),
            yap: 0,
            grace: GRACE,
            progress: Arc::default(),
        };
        (worker, heard)
    }

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn a_slow_engine_leaves_a_guess_waiting_and_never_a_phrase_or_the_final_reading() {
        for phrase in [true, false] {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let (worker, _heard) = after_a_read_of(HOUR, Takes(Duration::ZERO, seen.clone()));
            let (jobs, taken) = channel();
            let thread = std::thread::spawn(move || worker.run(taken));
            jobs.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            assert!(seen.lock().unwrap().is_empty(), "the guess has to wait");
            if phrase {
                jobs.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
            } else {
                let (reply, answer) = channel();
                let windows = vec![vec![0.0; 2000]];
                jobs.send(Job::Final(windows, Instant::now(), reply))
                    .unwrap();
                answer.recv_timeout(CEILING).expect("it rests for an hour");
            }
            wait_for_reads(&seen, 1);
            assert_eq!(*seen.lock().unwrap(), [2000]);
            drop(jobs);
            thread.join().unwrap();
        }
    }

    #[test]
    fn a_slow_engine_rests_as_long_as_it_read_and_a_quick_one_not_at_all() {
        let ms = Duration::from_millis;
        let rest = |took| {
            let (mut worker, _heard) = after_a_read_of(took, Takes(took, Arc::default()));
            worker.open = Some((0, vec![0.0; 1000], false));
            worker.rest()
        };
        for quick in [0, 60, 300] {
            assert_eq!(rest(ms(quick)), None, "{quick} ms");
        }
        let long = rest(HOUR).expect("it rests");
        assert!(long <= HOUR && long > HOUR / 2, "{long:?}");
        // Once it has rested, and for a guess that is shown with the phrase before it, it reads.
        let (mut worker, _heard) = after_a_read_of(ms(400), Takes(ms(400), Arc::default()));
        worker.open = Some((1, vec![0.0; 1000], false));
        std::thread::sleep(ms(450));
        assert_eq!(worker.rest(), None);
        worker.took = HOUR;
        assert!(worker.rest().is_some());
        worker.held.push(Heard {
            slot: 0,
            sure: true,
            said: Said::default(),
            yap: 0,
        });
        assert_eq!(worker.rest(), None);
    }

    #[test]
    fn a_quick_engine_reads_every_guess_and_phrase_in_the_order_they_are_made() {
        let (jobs, sent) = channel();
        let mut feeder = Transcriber::new(Box::new(Slow));
        feeder.jobs = Some(jobs);
        let mut phrases = Phrases::shown();
        let words = |ms| [tone(ms, 0.14), tone(300, 0.001)].concat();
        let long = tone(1000, 0.001);
        let sound = [&long, &words(1700), &words(900), &long, &words(1300), &long];
        for chunk in sound.map(|part| part.as_slice()).concat().chunks(320) {
            phrases.push(chunk, false);
            feeder.feed(&phrases);
        }
        // What is read of it: all but a sound that its last guess had.
        let (mut before, mut want) = ((usize::MAX, 0), Vec::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let t = Transcriber::new(Box::new(Takes(Duration::from_millis(60), seen.clone())));
        for job in sent.try_iter() {
            let (Job::Open(slot, ref pcm, _) | Job::Sealed(slot, ref pcm)) = job else {
                panic!("only guesses and phrases are fed");
            };
            let this = (slot, pcm.len());
            if this != before {
                want.push(this.1);
            }
            before = this;
            t.send(job).unwrap();
            wait_for_reads(&seen, want.len());
        }
        assert!(want.len() > 10, "{want:?}");
        assert_eq!(*seen.lock().unwrap(), want);
    }

    #[test]
    fn a_slow_engines_last_word_does_not_wait_for_a_second_guess() {
        let took = Duration::from_millis(350);
        let (worker, heard) = after_a_read_of(Duration::ZERO, Takes(took, Arc::default()));
        let (jobs, taken) = channel();
        std::thread::spawn(move || worker.run(taken));
        jobs.send(Job::Open(0, vec![0.0; 1000], false)).unwrap();
        let guess = heard.recv_timeout(CEILING).unwrap().said.words;
        let words: Vec<&str> = guess.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, ["one", "two"]);
    }

    #[test]
    fn a_pause_is_told_once_wherever_the_guess_before_it_fell() {
        // A guess is made every 0.3 s of speech, so in one length of 15 it falls just where the pause begins.
        for ms in (900..1500).step_by(20) {
            let (jobs, sent) = channel();
            let mut t = Transcriber::new(Box::new(Slow));
            t.jobs = Some(jobs);
            let mut phrases = Phrases::shown();
            let sound = [tone(300, 0.001), tone(ms, 0.14), tone(400, 0.001)].concat();
            for chunk in sound.chunks(320) {
                phrases.push(chunk, false);
                t.feed(&phrases);
            }
            let whole = phrases.open().expect("the phrase is open").len();
            let guesses: Vec<(usize, bool)> = sent
                .try_iter()
                .filter_map(|job| match job {
                    Job::Open(_, pcm, paused) => Some((pcm.len(), paused)),
                    _ => None,
                })
                .collect();
            let told: Vec<_> = guesses.iter().filter(|(_, paused)| *paused).collect();
            assert_eq!(told, [&(whole, true)], "{ms} ms of speech: {guesses:?}");
        }
    }

    #[test]
    fn a_guess_of_the_same_sound_shows_its_last_word_and_is_not_read_again() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::new(Box::new(engine));
        release.send(()).unwrap();
        t.send(Job::Open(0, vec![0.0; 1000], false)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        let (begun, mut shown) = (Instant::now(), Vec::new());
        while shown.is_empty() {
            assert!(begun.elapsed() < CEILING, "the word never came");
            shown = t.collect(0).tentative;
        }
        assert_eq!(shown[0].text, "1000");
        assert_eq!(*seen.lock().unwrap(), [1000]);
    }

    #[test]
    fn a_phrase_is_shown_together_with_the_guess_for_what_follows_it() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::new(Box::new(engine));
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
        t.send(Job::Open(1, vec![0.0; 3000], true)).unwrap();
        release.send(()).unwrap();
        release.send(()).unwrap();
        wait_for_reads(&seen, 3);
        // The phrase has been read, the guess is being read: nothing is shown yet.
        assert!(t.collect(1).sure.is_empty());
        release.send(()).unwrap();
        let begun = Instant::now();
        loop {
            let words = t.collect(1);
            if !words.sure.is_empty() {
                assert_eq!(words.sure[0].text, "2000");
                // Two messages, one after the other: the second may be a moment behind.
                while t.collect(1).tentative.is_empty() && words.tentative.is_empty() {
                    assert!(begun.elapsed() < CEILING, "the guess never came");
                }
                break;
            }
            assert!(begun.elapsed() < CEILING, "the phrase never came");
        }
    }

    #[test]
    fn phrases_that_queue_up_behind_a_slow_engine_are_shown_one_by_one() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::new(Box::new(engine));
        t.send(Job::Sealed(0, vec![0.0; 1000])).unwrap();
        wait_for_reads(&seen, 1);
        // Each reading takes so long that the next phrase and a guess after it wait when it ends.
        for slot in 1..4 {
            t.send(Job::Sealed(slot, vec![0.0; 1000 + slot])).unwrap();
            t.send(Job::Open(slot + 1, vec![0.0; 500], false)).unwrap();
            release.send(()).unwrap();
            wait_for_reads(&seen, slot + 1);
            let sure = t.collect(slot + 1).sure;
            assert_eq!(sure.len(), 1, "the phrase before is there");
            assert_eq!(sure[0].text, (999 + slot).to_string());
        }
        drop(release); // or the transcriber waits for the last reading
    }

    #[test]
    fn the_final_reading_goes_ahead_of_the_preview_that_waits() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let t = Transcriber::new(Box::new(engine));
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // Queued behind the read in progress: the phrase and the guess that wait are dropped.
        t.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
        t.send(Job::Open(1, vec![0.0; 3000], true)).unwrap();
        let (reply, answer) = channel();
        t.send(Job::Final(vec![vec![0.0; 500]], Instant::now(), reply))
            .unwrap();
        release.send(()).unwrap();
        release.send(()).unwrap();
        let (read, _) = answer.recv_timeout(CEILING).unwrap();
        assert_eq!(read[0].as_deref().unwrap(), "500");
        assert_eq!(*seen.lock().unwrap(), [1000, 500]);
    }

    /// Reads at half real time: takes twice as long as the audio it is given.
    struct Slow;

    impl Engine for Slow {
        fn name(&self) -> &str {
            "slow"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            std::thread::sleep(Duration::from_micros(
                2 * audio.len() as u64 * 1_000_000 / u64::from(SAMPLE_RATE),
            ));
            Ok("slow words".into())
        }
    }

    #[test]
    fn a_model_that_reads_at_half_real_time_is_not_taken_for_hung() {
        let mut t = Transcriber::new(Box::new(Slow));
        let mut phrases = Phrases::default();
        let tone = |ms: usize, amp: f32| -> Vec<f32> {
            (0..ms * 16).map(|i| amp * (i as f32 * 0.3).sin()).collect()
        };
        phrases.push(&tone(300, 0.001), false);
        phrases.push(&tone(3000, 0.14), false);
        let reading = t.finish(&mut phrases, Vec::new());
        assert_eq!(reading.text, "slow words");
        assert_eq!(reading.problem, None);
        assert!(!t.died());
    }

    #[test]
    fn the_shortest_guess_may_take_as_long_as_a_whole_window() {
        // 9 s a read on a rented machine without a graphics chip; a home machine may take three times that.
        assert!(bound(GRACE, FIRST_GUESS) > 3 * Duration::from_secs(9));
    }

    /// A grace far shorter than the real one: the tests below are about what the bound counts,
    /// never about how fast a read goes.
    const GRACE_FOR_TESTS: Duration = Duration::from_millis(100);

    /// A tone, for a phrase that is speech.
    fn tone(ms: usize, amp: f32) -> Vec<f32> {
        (0..ms * 16).map(|i| amp * (i as f32 * 0.3).sin()).collect()
    }

    /// Blocks a read of exactly `hold` samples until the test lets it go; any other read answers
    /// at once with the audio's length.
    struct HoldsOne {
        hold: usize,
        seen: Arc<Mutex<Vec<usize>>>,
        release: Receiver<()>,
    }

    impl Engine for HoldsOne {
        fn name(&self) -> &str {
            "holds one"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            self.seen.lock().unwrap().push(audio.len());
            if audio.len() == self.hold {
                self.release.recv().map_err(|_| Error::new("released"))?;
            }
            Ok(audio.len().to_string())
        }
    }

    #[test]
    fn a_yap_with_no_speech_waits_for_no_guess_and_the_guess_is_forgotten() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::with_grace(Box::new(engine), GRACE_FOR_TESTS);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // "Hear me" ends while the guess is still held: a final reading queued behind it would
        // wait out the grace and take the engine for dead.
        let reading = t.finish(&mut Phrases::default(), Vec::new());
        assert_eq!(reading, Reading::default());
        assert!(!t.died());
        // The guess finishes after its yap ended: it is not shown in the next one.
        release.send(()).unwrap();
        let (reply, answer) = channel();
        t.send(Job::Final(Vec::new(), Instant::now(), reply))
            .unwrap();
        answer.recv_timeout(CEILING).unwrap();
        assert!(t.collect(0).tentative.is_empty());
    }

    /// Speech of a few hundred ms, the quiet before it first.
    fn short_speech() -> Phrases {
        let mut phrases = Phrases::default();
        phrases.push(&tone(300, 0.001), false);
        phrases.push(&tone(400, 0.14), false);
        phrases
    }

    #[test]
    fn a_final_reading_behind_a_long_guess_is_not_taken_for_hung() {
        // A guess of 8 s, which the bound allows tens of seconds, is held. The final reading's
        // own bound (the grace and three times its speech, a second or two) used to run from
        // when it was queued, so it ran out while the guess was still held. The guess is let go
        // only after that long, and nothing here asserts how long a read takes.
        const HELD_FOR: Duration = Duration::from_secs(3);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (release, gate) = channel();
        let guess = 8 * SAMPLE_RATE as usize;
        let engine = HoldsOne {
            hold: guess,
            seen: seen.clone(),
            release: gate,
        };
        let mut t = Transcriber::with_grace(Box::new(engine), GRACE_FOR_TESTS);
        t.send(Job::Open(0, vec![0.0; guess], true)).unwrap();
        wait_for_reads(&seen, 1);
        std::thread::spawn(move || {
            std::thread::sleep(HELD_FOR);
            let _ = release.send(());
        });
        let reading = t.finish(&mut short_speech(), Vec::new());
        assert_eq!(reading.problem, None);
        assert!(!t.died());
        // The final reading's words, not the guess's.
        assert!(
            reading.text.parse::<usize>().unwrap() < guess,
            "{reading:?}"
        );
    }

    /// `finish` on a thread of its own: a bound that is gone makes the test fail after `CEILING`
    /// instead of hanging with it. Returns the reading and whether the engine was taken for dead.
    fn finish_in_time(mut t: Transcriber, mut phrases: Phrases) -> (Reading, bool) {
        let (done, finished) = channel();
        std::thread::spawn(move || {
            let reading = t.finish(&mut phrases, Vec::new());
            let _ = done.send((reading, t.died()));
        });
        finished
            .recv_timeout(CEILING)
            .expect("finish never came back: nothing bounds the read")
    }

    #[test]
    fn a_read_held_past_its_own_bound_is_taken_for_hung() {
        // Never let go: `finish` returns once the final read's own bound has passed.
        let (_hold, gate) = channel();
        let engine = Held {
            seen: Arc::default(),
            release: gate,
        };
        let t = Transcriber::with_grace(Box::new(engine), GRACE_FOR_TESTS);
        let (reading, died) = finish_in_time(t, short_speech());
        assert!(reading.problem.is_some());
        assert!(died);
    }

    #[test]
    fn a_guess_held_past_its_own_bound_is_taken_for_hung_when_the_final_waits_behind_it() {
        // The guess never ends, so the final reading never starts: the guess's bound is the one
        // that runs out, and the engine is taken for dead with the preview's words as the fallback.
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (_hold, gate) = channel();
        let engine = Held {
            seen: seen.clone(),
            release: gate,
        };
        let t = Transcriber::with_grace(Box::new(engine), GRACE_FOR_TESTS);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        let (reading, died) = finish_in_time(t, short_speech());
        assert!(reading.problem.is_some());
        assert!(died);
        assert_eq!(*seen.lock().unwrap(), [1000], "the final was never read");
    }

    /// Fails its first read, then reads as the stub does.
    struct FailsOnce(bool);

    impl Engine for FailsOnce {
        fn name(&self) -> &str {
            "fails once"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            if !std::mem::replace(&mut self.0, true) {
                return Err(Error::new("out of memory"));
            }
            Ok(audio.len().to_string())
        }
    }

    #[test]
    fn a_window_that_fails_does_not_stop_the_next_from_being_read() {
        let t = Transcriber::new(Box::new(FailsOnce(false)));
        let (reply, answer) = channel();
        let windows = vec![vec![0.0; 100], vec![0.0; 200]];
        t.send(Job::Final(windows, Instant::now(), reply)).unwrap();
        let (read, _) = answer.recv_timeout(CEILING).unwrap();
        assert!(read[0].is_err());
        assert_eq!(read[1].as_deref().unwrap(), "200");
    }

    /// Wants the whole sound, and says how much it was given.
    struct Whole(Arc<Mutex<Vec<usize>>>);

    impl Engine for Whole {
        fn name(&self) -> &str {
            "whole"
        }
        fn read(&mut self, audio: &[f32]) -> Result<String> {
            self.0.lock().unwrap().push(audio.len());
            Ok(audio.len().to_string())
        }
        fn whole_sound(&self) -> bool {
            true
        }
    }

    /// What Cohere is given of a yap, once it is seen that no piece is too long or without speech, and how many
    /// samples it is not given: none of a voice.
    fn given(parts: &[Vec<f32>]) -> (Vec<Vec<f32>>, usize) {
        let loud = |sound: &[f32]| sound.iter().filter(|s| s.abs() > 0.05).count();
        let sound = parts.concat();
        let mut phrases = Phrases::default();
        phrases.push(&sound, false);
        phrases.speech();
        let pieces = with_pauses(&sound, phrases.places());
        assert!(pieces.iter().all(|p| p.len() <= UNCUT && loud(p) > 0));
        let given = pieces.concat();
        assert_eq!(loud(&given), loud(&sound));
        assert!(given.len() < sound.len() || given == sound);
        (pieces, sound.len() - given.len())
    }

    #[test]
    fn no_piece_without_speech_is_read_wherever_the_last_word_falls() {
        let (room, voice) = (|ms| tone(ms, 0.001), |ms| tone(ms, 0.14));
        // Phrases of 2.6 s with pauses of 0.7 s, the last of them ended by quiet or by a tap.
        for end in (30_000..=36_000).step_by(500) {
            for quiet in [3000, 0] {
                let mut parts = vec![room(end - 9 * 3300 + 700), voice(2600)];
                for _ in 0..8 {
                    parts.extend([room(700), voice(2600)]);
                }
                parts.push(room(quiet));
                let (pieces, left_out) = given(&parts);
                assert_eq!(left_out, 0);
                let tiny = pieces.iter().any(|p| p.len() < 8 * 16_000);
                assert!(pieces.len() == 1 || !tiny);
            }
        }
        // A short sound needs no phrase to be read, and of a long one without any nothing is.
        assert_eq!(with_pauses(&room(3000), &[]).len(), 1);
        assert!(with_pauses(&room(36_000), &[]).is_empty());
    }

    #[test]
    fn of_a_pause_only_what_does_not_fit_is_left_out_and_no_word_the_judge_missed() {
        let (room, voice) = (|ms| tone(ms, 0.001), |ms| tone(ms, 0.14));
        // A word too short for a phrase in the middle of 30 s of quiet.
        let mut parts = vec![room(500), voice(2600), room(15_000), voice(140)];
        parts.extend([room(15_000), voice(4000), room(3000)]);
        let (pieces, left_out) = given(&parts);
        assert_eq!((pieces.len(), left_out), (2, 0));
        // Somebody thinks for 40 s before the first word, and before the last.
        for (last, count) in [(2600, 2), (300, 2), (140, 1)] {
            let parts = [room(40_000), voice(400), room(40_000), voice(last)];
            let (pieces, left_out) = given(&parts);
            assert_eq!(pieces.len(), count);
            assert!(left_out > 0);
        }
    }

    #[test]
    fn a_long_sound_is_cut_in_the_longest_pause_around_its_middle_and_no_piece_is_a_mere_word() {
        let (room, voice) = (|ms| tone(ms, 0.001), |ms| tone(ms, 0.14));
        // Pauses of 2 s at 4 s, of 1.2 s at 17 s and of 0.6 s at 25 s: the second is it.
        let mut parts = vec![room(500), voice(4000), room(2000), voice(5000)];
        parts.extend([room(500), voice(5500), room(1200), voice(6800)]);
        parts.extend([room(600), voice(7000), room(500), voice(5000)]);
        let (pieces, _) = given(&parts);
        // The judge keeps up to 0.3 s and what is over a pause of 0.4 s before a phrase.
        let first = pieces[0].len() / 16;
        assert_eq!(pieces.len(), 2);
        assert!((17_500..=18_700).contains(&first), "{first}");
        // The longest pause of all is the one before the last word, at 38 s.
        parts.extend([room(3000), voice(300)]);
        assert_eq!(given(&parts).0.len(), 2);
    }

    #[test]
    fn an_engine_that_wants_it_reads_the_whole_sound_and_nothing_if_nobody_spoke() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let mut t = Transcriber::new(Box::new(Whole(seen.clone())));
        // The judge keeps well under a second of this.
        let sound = [tone(2000, 0.001), tone(400, 0.14), tone(3000, 0.001)].concat();
        let mut phrases = Phrases::default();
        phrases.push(&sound, false);
        let len = sound.len();
        assert_eq!(t.finish(&mut phrases, sound).text, len.to_string());
        let quiet = tone(3000, 0.001);
        let mut phrases = Phrases::default();
        phrases.push(&quiet, false);
        assert_eq!(t.finish(&mut phrases, quiet), Reading::default());
        assert_eq!(*seen.lock().unwrap(), [len]);
    }

    #[test]
    fn a_whole_sound_that_reads_as_nonsense_is_read_by_its_phrases_and_that_is_said() {
        /// Reads nothing longer than this, or nothing at all.
        struct Short(usize);
        impl Engine for Short {
            fn name(&self) -> &str {
                "short"
            }
            fn read(&mut self, audio: &[f32]) -> Result<String> {
                if audio.len() > self.0 {
                    return Err(Error::new("a loop"));
                }
                Ok("the phrases".into())
            }
            fn whole_sound(&self) -> bool {
                true
            }
        }
        let sound = [tone(2000, 0.001), tone(400, 0.14), tone(3000, 0.001)].concat();
        for (longest, text, said) in [
            (
                sound.len() - 1,
                "the phrases",
                "Check the words: not all was made out",
            ),
            (0, "", "Could not make out what was said"),
        ] {
            let mut t = Transcriber::new(Box::new(Short(longest)));
            let mut phrases = Phrases::default();
            phrases.push(&sound, false);
            let reading = t.finish(&mut phrases, sound.clone());
            assert_eq!(reading.text, text);
            let error = reading.problem.unwrap();
            assert!(error.0.contains("a loop"), "{error}");
            assert_eq!(error.plain(), said);
            if longest > 0 {
                // The next yap's preview is not taken for this one's.
                t.send(Job::Open(0, vec![0.0; 100], true)).unwrap();
                let begun = Instant::now();
                while t.collect(0).tentative.is_empty() {
                    assert!(begun.elapsed() < CEILING, "the preview never came");
                }
            }
        }
    }

    /// Reads for `READ`, half of it each in its encoder and its decoder, once the test lets it go.
    struct Tells(Receiver<()>);

    const READ: Duration = Duration::from_millis(10);

    impl Engine for Tells {
        fn name(&self) -> &str {
            "tells"
        }
        fn read(&mut self, _: &[f32]) -> Result<String> {
            self.0.recv().map_err(|_| Error::new("released"))?;
            std::thread::sleep(READ);
            Ok("secret".into())
        }
        fn spent(&self) -> (Duration, Duration) {
            (READ / 2, READ / 2)
        }
    }

    #[test]
    fn a_yaps_times_tell_the_wait_from_the_read_and_hold_no_words() {
        let (release, gate) = channel();
        let t = Transcriber::new(Box::new(Tells(gate)));
        t.send(Job::Sealed(0, vec![0.0; 1600])).unwrap();
        while t.progress.state().1.is_none() {
            std::thread::yield_now();
        }
        let ended = Instant::now();
        let (reply, answer) = channel();
        let windows = vec![vec![0.0; 16000], vec![0.0; 8000]];
        t.send(Job::Final(windows, ended, reply)).unwrap();
        // The phrase holds the final reading up for this long.
        std::thread::sleep(5 * READ);
        for _ in 0..3 {
            release.send(()).unwrap();
        }
        let (_, times) = answer.recv_timeout(CEILING).unwrap();
        assert_eq!(times.sound, Duration::from_millis(1500));
        assert!(times.wait >= 6 * READ, "{times}");
        assert!(times.read >= 2 * READ, "{times}");
        assert!(times.wait + times.read <= ended.elapsed(), "{times}");
        assert_eq!((times.encode, times.decode), (READ, READ), "both windows");
        let shown = Times {
            read: Duration::from_millis(972),
            wait: Duration::from_millis(464),
            ..times
        };
        assert_eq!(
            shown.to_string(),
            "sound 1.50 s, wait 464 ms, read 972 ms (encode 10, decode 10)"
        );
    }

    /// The total length of each window.
    fn sizes(phrases: &[usize], max: usize) -> Vec<usize> {
        windows(phrases, max)
            .into_iter()
            .map(|span| phrases[span].iter().sum())
            .collect()
    }

    #[test]
    fn a_short_yap_is_one_reading() {
        assert_eq!(windows(&[10, 10, 10], 30).len(), 1);
        assert_eq!(sizes(&[10, 10, 10], 30), [30]);
        assert!(windows(&[], 30).is_empty());
    }

    #[test]
    fn a_long_yap_is_cut_between_phrases_never_inside_one() {
        // Each window is whole phrases and no longer than the limit.
        assert_eq!(windows(&[10, 10, 10, 5, 20, 3], 25), [0..2, 2..4, 4..6]);
        assert_eq!(sizes(&[10, 10, 10, 5, 20, 3], 25), [20, 15, 23]);
        // A phrase longer than the limit is a reading of its own.
        assert_eq!(windows(&[10, 40, 3], 25), [0..1, 1..2, 2..3]);
    }
}
