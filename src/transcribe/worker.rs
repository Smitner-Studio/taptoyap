//! The transcriber: the worker thread that owns the engine, and what the core needs around it.
//! `feed` never waits on a read. A sealed phrase is read for the pop-up, unless its last guess had the
//! same sound. The open piece is only a guess, which a newer one replaces if it has not started, so the
//! preview never queues behind itself. The final reading goes ahead of both and drops what waits.
//!
//! An engine that reads the yap in parts (`Engine::in_parts`) reads each for good as soon as it is over, ahead of the preview.
//! Once in each quiet (`Phrases::hushed`) it reads what is left, as if the yap were over: if nothing sounds after that, these are the
//! words, and the tap waits for nothing, or for the end of that reading. The final reading takes all those words and reads what
//! is missing: the end (`Phrases::ended`), and any part that failed.
//!
//! A read cannot be stopped, so the tap waits for the one it meets. An engine that reads slower than guesses
//! are made would never be free, so it rests between them (`Worker::rest`). What counts is how long its
//! last read took, not which engine it is.

use super::{Engine, Reading, Said, Times, Words};
use crate::capture::{SAMPLE_RATE, length};
use crate::phrase::{self, PART_MOST, Phrases, Spans};
use crate::{Error, Result};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use taptoyap_ears::reading::{UNSURE, joined, or_again, read_pieces};
use taptoyap_ears::{measure_refresh, nonsense::is_nonsense, steady::Line};

/// A guess is made after this much new speech in the open piece.
const GUESS_EVERY: usize = SAMPLE_RATE as usize * 3 / 10;
/// The first guess of a piece waits for this much: a model given less writes what was not said.
const FIRST_GUESS: usize = SAMPLE_RATE as usize * 6 / 10;
/// The silence put before and after a short yap when its engine is asked again (`Engine::needs_silence`): 0.5 s.
const AROUND: usize = SAMPLE_RATE as usize / 2;
const DIED: &str = "the model thread died or hung";
const NOTHING: &str = "it heard no words in what was said";

enum Job {
    Sealed(usize, Vec<f32>),
    /// The open piece so far, and whether the words have paused, so that none is cut off at its end.
    Open(usize, Vec<f32>, bool),
    /// A part of the yap that is over, and where it lies.
    Part(Range<usize>, Vec<f32>),
    /// All that is left of the yap in a quiet that may be its end, and where it lies.
    Left(Range<usize>, Vec<f32>),
    Final(Yap, Sender<Answer>),
    /// The yap ended with nothing to read: forget what waits, answer nothing.
    Reset,
}

/// A yap that is over: all its sound, where to read in it, and when it ended.
struct Yap {
    sound: Vec<f32>,
    spans: Spans,
    ended: Instant,
    /// See `Transcriber::finish_short`.
    short: bool,
}

/// An error stands for no reading at all, a `Reading` for what is typed, no words included.
type Answer = (Result<Reading>, Times);

/// When the read the worker is in must end by; none between reads.
type Deadline = Arc<Mutex<Option<Instant>>>;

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
    /// See `Engine::in_parts`.
    in_parts: bool,
    /// See `Engine::needs_silence`.
    needs_silence: bool,
    jobs: Option<Sender<Job>>,
    heard: Receiver<Heard>,
    thread: Option<JoinHandle<()>>,
    /// This yap, until `finish`: parts and phrases handed over, the last quiet (`Phrases::hushed`), the open piece's length at the
    /// last guess and whether the words had paused then,
    /// and the preview's words per phrase (the fallback of a yap that cannot be read).
    parts: usize,
    hushed: Option<usize>,
    sent: usize,
    guessed: (usize, bool),
    previews: Vec<String>,
    died: bool,
    yap: u64,
    deadline: Deadline,
}

impl Transcriber {
    /// Start the worker thread, which owns `engine` until the transcriber is dropped.
    pub fn new(engine: Box<dyn Engine>) -> Transcriber {
        let (name, in_parts) = (engine.name().to_string(), engine.in_parts());
        let needs_silence = engine.needs_silence();
        let (jobs, job_rx) = channel();
        let (out, heard) = channel();
        let trace = crate::traced();
        let deadline = Deadline::default();
        let set = deadline.clone();
        let thread = std::thread::spawn(move || {
            Worker {
                engine,
                out,
                trace,
                parts: VecDeque::new(),
                left: None,
                texts: HashMap::new(),
                sealed: VecDeque::new(),
                open: None,
                last: None,
                held: Vec::new(),
                took: Duration::ZERO,
                ended: Instant::now(),
                yap: 0,
                deadline: set,
            }
            .run(job_rx);
        });
        Transcriber {
            name,
            in_parts,
            needs_silence,
            jobs: Some(jobs),
            heard,
            thread: Some(thread),
            parts: 0,
            hushed: None,
            sent: 0,
            guessed: (0, false),
            previews: Vec::new(),
            died: false,
            yap: 0,
            deadline,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Hand the worker what the pop-up's phrase judge has found since the last call, and return the words it
    /// has finished, for the pop-up. A preview that cannot be read shows nothing: the final reading is what
    /// reports a failing engine.
    /// `sound` is the end of what the judge was given, all that `Phrases::loose` told before the last push.
    pub fn feed(&mut self, phrases: &Phrases, sound: &[f32]) -> Words {
        let gone = phrases.pushed() - sound.len();
        let part = |span: Range<usize>| sound[span.start - gone..span.end - gone].to_vec();
        let sealed = phrases.sealed();
        for (slot, span) in sealed.iter().enumerate().skip(self.sent) {
            let _ = self.send(Job::Sealed(slot, part(span.clone())));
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
            self.guessed = (open.len(), paused);
            let _ = self.send(Job::Open(sealed.len(), part(open), paused));
        }
        self.collect(sealed.len())
    }

    /// Hand the worker the parts of the yap that are over since the last call and, once in each quiet, what is left of it.
    /// `sound` is all of it so far.
    pub fn read_ahead(&mut self, phrases: &Phrases, sound: &[f32]) {
        if !self.in_parts {
            return;
        }
        for part in &phrases.parts()[self.parts..] {
            let _ = self.send(Job::Part(part.clone(), sound[part.clone()].to_vec()));
        }
        self.parts = phrases.parts().len();
        let hushed = phrases.hushed();
        if hushed.is_some() && hushed != self.hushed {
            self.hushed = hushed;
            let (spans, now) = (phrases.ended(), phrases.pushed());
            // A longer sound is read in several pieces.
            if !spans.left().is_empty() && now - spans.rest <= PART_MOST {
                let _ = self.send(Job::Left(spans.rest..now, sound[spans.rest..now].to_vec()));
            }
        }
    }

    /// Whether the engine's words for a short yap are judged by a second reading (`finish_short`).
    pub fn needs_silence(&self) -> bool {
        self.needs_silence
    }

    /// The yap ended: read `sound` where `spans` says, but for what was read already. One that cannot be
    /// read, or a worker that is gone or reads past its bound, gives the preview's words
    /// and a problem; such a worker is left behind (never joined) and read from no more. A yap
    /// with no speech reads nothing and waits for nothing, however long the guess in progress is;
    /// so ending "Hear me" does not notice an engine that is already hung, and the next yap with
    /// speech does.
    pub fn finish(&mut self, sound: Vec<f32>, spans: Spans) -> Reading {
        self.end(sound, spans, false)
    }

    /// `finish` for a short yap that a hand ended (`Phrases::short`): its words count only if the engine writes
    /// some amid silence too (`Engine::needs_silence`), and none is no problem.
    pub fn finish_short(&mut self, sound: Vec<f32>, speech: Vec<Range<usize>>) -> Reading {
        let spans = Spans {
            speech,
            ..Default::default()
        };
        self.end(sound, spans, true)
    }

    fn end(&mut self, sound: Vec<f32>, spans: Spans, short: bool) -> Reading {
        let ended = Instant::now();
        let mut reading = Reading::default();
        if spans.speech.is_empty() {
            self.died = self.send(Job::Reset).is_err();
        } else {
            let yap = Yap {
                sound,
                spans,
                ended,
                short,
            };
            let (reply, answer) = channel();
            let sent = self.send(Job::Final(yap, reply));
            let answer = sent.ok().and_then(|()| self.answer(&answer));
            self.died = answer.is_none();
            // A preview that finished while the final reading waited is still the best fallback.
            self.collect(usize::MAX);
            let (read, times) = answer.unwrap_or_else(|| (Err(Error::new(DIED)), Times::default()));
            reading = settled(read, &self.previews);
            reading.times = times;
            if short {
                // It is read though it may be no voice: then no words are the answer, and nothing has failed.
                reading.problem.take_if(|p| p.0 == NOTHING);
            }
        }
        if self.died {
            // A hung model never ends its thread, and joining it would hang the core in its place.
            self.thread = None;
        }
        (self.parts, self.hushed) = (0, None);
        (self.sent, self.guessed) = (0, (0, false));
        self.previews.clear();
        self.yap += 1;
        reading
    }

    /// The final reading's answer; `None` if the worker died or hangs. Each read is judged by its own
    /// bound: a guess the final reading waits behind does not use up the final reading's.
    fn answer<T>(&self, answer: &Receiver<T>) -> Option<T> {
        loop {
            match answer.recv_timeout(Duration::from_millis(50)) {
                Ok(read) => return Some(read),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) if self.hung() => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// Whether the read the worker is in has run past its bound.
    fn hung(&self) -> bool {
        let deadline = *self.deadline.lock().unwrap();
        deadline.is_some_and(|end| Instant::now() >= end)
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

/// What is typed of a yap, and what is said of it. The preview's words stand in for the whole of one
/// that could not be read: its phrases are not the final reading's (`Phrases::shown`). A yap whose speech
/// reads as no words at all is a problem: the final reading is the authority and nothing is typed, but it
/// must not end as if all were well.
fn settled(read: Result<Reading>, previews: &[String]) -> Reading {
    let mut reading = read.unwrap_or_else(|e| Reading {
        text: joined(previews),
        problem: Some(e),
        ..Default::default()
    });
    let plain = if reading.text.is_empty() {
        reading.problem.get_or_insert_with(|| Error::new(NOTHING));
        "Could not make out what was said"
    } else {
        "Check the words: not all was made out"
    };
    reading.problem = reading.problem.map(|p| p.say(plain));
    reading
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
            if self.hung() {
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
    parts: VecDeque<(Range<usize>, Vec<f32>)>,
    /// What was left of the yap in the last quiet.
    left: Option<(Range<usize>, Vec<f32>)>,
    /// The words of the parts read so far, and of what was left in each quiet, by their place. One that failed or had no words
    /// is not in it.
    texts: HashMap<Range<usize>, String>,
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
    deadline: Deadline,
}

/// What the last guess was: of which piece, how much audio it had, its words, and the line they stand in.
struct Last {
    slot: usize,
    len: usize,
    said: Said,
    line: Line,
}

impl Worker {
    fn run(mut self, jobs: Receiver<Job>) {
        loop {
            let idle = self.parts.is_empty() && self.left.is_none();
            if idle && self.sealed.is_empty() && self.open.is_none() {
                match jobs.recv() {
                    Ok(job) => self.take(job),
                    Err(_) => return,
                }
            }
            for job in jobs.try_iter() {
                self.take(job);
            }
            if let Some((place, pcm)) = self.parts.pop_front().or_else(|| self.left.take()) {
                if let Ok((text, false)) = self.read(&[pcm], "part", &mut Times::default())
                    && !text.is_empty()
                {
                    self.texts.insert(place, text);
                }
                continue;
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
            let said = match self.known(slot, pcm.len()).map(|l| l.said.clone()) {
                Some(said) => Some(said),
                None => self.hear(slot, sure, &pcm),
            };
            if let Some(mut said) = said {
                if !sure {
                    let last = self.last.take().filter(|l| l.slot == slot);
                    let mut line = last.map(|l| l.line).unwrap_or_default();
                    // A slow engine's second guess would bring the last word seconds later.
                    let whole = paused || self.slow();
                    let words = line.guess(&said.words, whole).to_vec();
                    self.last = Some(Last {
                        slot,
                        len: pcm.len(),
                        said: said.clone(),
                        line,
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

    /// The words of a phrase or of a guess. A read that fails or makes no sense shows nothing: the yap
    /// is read again at the end.
    fn hear(&mut self, slot: usize, sure: bool, pcm: &[f32]) -> Option<Said> {
        let begun = Instant::now();
        let said = self.timed(pcm.len(), |engine| engine.hear(pcm));
        (self.took, self.ended) = (begun.elapsed(), Instant::now());
        let place = if sure { "phrase" } else { "guess" };
        self.trace(pcm, place, &said.as_ref().map(|s| &s.text));
        let mut said = said.ok().filter(|s| !is_nonsense(&s.text, pcm.len()))?;
        self.measure(slot, pcm, &mut said);
        Some(said)
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Sealed(slot, pcm) => {
                self.sealed.push_back((slot, pcm));
                self.open = None; // the piece it was a guess for is this phrase now
            }
            Job::Open(slot, pcm, paused) => self.open = Some((slot, pcm, paused)),
            Job::Part(part, pcm) => self.parts.push_back((part, pcm)),
            // If more is said it is read for nothing, and the tap would wait for a slow engine.
            Job::Left(left, pcm) => self.left = (!self.slow()).then_some((left, pcm)),
            Job::Reset => {
                self.held.clear();
                self.forget();
                self.timed(0, |engine| engine.forget());
            }
            Job::Final(yap, reply) => {
                self.tell(); // the best there is if the final reading fails
                let begun = Instant::now();
                let mut times = Times {
                    sound: length(yap.sound.len()),
                    wait: begun - yap.ended,
                    ..Default::default()
                };
                let read = self.words(&yap, &mut times);
                times.read = begun.elapsed() - times.again.unwrap_or_default();
                self.forget();
                let _ = reply.send((read, times));
                self.timed(0, |engine| engine.forget()); // nobody waits for this
            }
        }
    }

    /// The yap is over: nothing that waits is read, and what is read from here on is the next one's.
    fn forget(&mut self) {
        self.parts.clear();
        self.left = None;
        self.texts.clear();
        self.sealed.clear();
        self.open = None;
        self.last = None;
        self.yap += 1;
    }

    /// The yap's words, read once more if they were not read or are nonsense (`or_again`). An error gives way to the
    /// preview's words.
    fn words(&mut self, yap: &Yap, times: &mut Times) -> Result<Reading> {
        let mut blank = false;
        let first = self.first(yap, times, &mut blank);
        let (text, problem) = or_again(first, || {
            let speech = &yap.spans.speech;
            let others = self.engine.other_pieces(&yap.sound, speech)?;
            Some(self.read(&others, "again", times))
        })?;
        let judged = yap.short && problem.is_none() && !text.is_empty();
        if judged && self.silent_amid_silence(&yap.sound, times) {
            eprintln!("taptoyap: words held back: a short yap in which nobody seems to speak");
            return Ok(Reading::default());
        }
        let blank = blank.then(|| Error::new(format!("{UNSURE}: a part read as no words")));
        Ok(Reading {
            text,
            problem: problem.or(blank),
            ..Default::default()
        })
    }

    /// The words of the parts, of which only those are read that were not read well while the yap went on, and of the
    /// rest. `blank` is set if one has no words then either, or the rest has none, though somebody talked there.
    fn first(&mut self, yap: &Yap, times: &mut Times, blank: &mut bool) -> Result<(String, bool)> {
        let (sound, spans) = (&yap.sound, &yap.spans);
        if !self.engine.in_parts() {
            let pieces = self.engine.pieces(sound, &spans.speech);
            return self.read(&pieces, "final", times);
        }
        let (mut texts, mut nonsense) = (Vec::new(), false);
        for part in &spans.parts {
            let (text, bad) = match self.texts.remove(part) {
                Some(text) => (text, false),
                None => self.read(&[sound[part.clone()].to_vec()], "final", times)?,
            };
            nonsense |= bad;
            *blank |= text.is_empty();
            texts.push(text);
        }
        let left = spans.left();
        if !left.is_empty() {
            // Read in the quiet, and nothing has sounded since.
            let whole = |at: &Range<usize>| at.start == spans.rest && at.end >= spans.sounded;
            let early = self.texts.iter().find(|(place, _)| whole(place));
            let (text, bad) = match early {
                Some((_, text)) => (text.clone(), false),
                None => {
                    let pieces = self.engine.pieces(&sound[spans.rest..], &left);
                    self.read(&pieces, "final", times)?
                }
            };
            nonsense |= bad;
            // Behind a part there is talking, too (`Phrases::ended`). Without parts this is the whole yap: see `settled`.
            *blank |= text.is_empty() && !spans.parts.is_empty();
            texts.push(text);
        }
        Ok((joined(&texts), nonsense))
    }

    /// Whether an engine that wrote words for `sound`, the whole of a short yap, writes none once silence stands
    /// around it: then nobody spoke. Not if this reading fails: the words stand.
    fn silent_amid_silence(&mut self, sound: &[f32], times: &mut Times) -> bool {
        let quiet = [0.0; AROUND];
        let begun = Instant::now();
        let piece = [&quiet[..], sound, &quiet].concat();
        let read = self.timed(piece.len(), |engine| engine.read_amid_silence(&piece));
        times.again = Some(begun.elapsed());
        self.trace(&piece, "amid silence", &read);
        read.is_ok_and(|text| !text.chars().any(char::is_alphanumeric))
    }

    /// The words of `pieces`, each read within a bound of its own, and whether any is nonsense for its length.
    fn read(
        &mut self,
        pieces: &[Vec<f32>],
        place: &str,
        times: &mut Times,
    ) -> Result<(String, bool)> {
        read_pieces(pieces, |piece| {
            let text = self.timed(piece.len(), |engine| engine.read(piece));
            let (encode, decode) = self.engine.spent();
            times.encode += encode;
            times.decode += decode;
            self.trace(piece, place, &text);
            text
        })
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

    /// Every read goes through here, and forgetting, which the graphics driver can hang in too: it is inside the
    /// engine's bound for `len` samples of sound, which is how the transcriber tells a slow call from a hung one.
    fn timed<R>(&mut self, len: usize, call: impl FnOnce(&mut dyn Engine) -> R) -> R {
        let bound = self.engine.patience(length(len));
        *self.deadline.lock().unwrap() = Some(Instant::now() + bound);
        let out = call(self.engine.as_mut());
        *self.deadline.lock().unwrap() = None;
        out
    }

    fn trace(&self, pcm: &[f32], place: &str, read: &dyn std::fmt::Debug) {
        if self.trace {
            let secs = pcm.len() as f32 / SAMPLE_RATE as f32;
            let frame = SAMPLE_RATE as usize / 50;
            let peak = pcm.chunks(frame).map(phrase::db).fold(f32::MIN, f32::max);
            eprintln!("trace {place} {secs:.2} s, peak {peak:.0} dBFS -> {read:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// The longest a test waits for a thread that is not meant to be stuck.
    const CEILING: Duration = Duration::from_secs(20);
    /// A grace far shorter than the real one, for the tests of what the bound counts, never of how fast
    /// a read goes.
    const SHORT: Duration = Duration::from_millis(100);

    type Cut = fn(&[f32], &[Range<usize>]) -> Vec<Vec<f32>>;

    fn spans(sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
        speech.iter().map(|s| sound[s.clone()].to_vec()).collect()
    }

    fn whole(sound: &[f32], _: &[Range<usize>]) -> Vec<Vec<f32>> {
        vec![sound.to_vec()]
    }

    fn closed_up(sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
        vec![spans(sound, speech).concat()]
    }

    /// An engine that answers as `read` does, to a piece of a yap or to a phrase of the preview.
    struct Does<F> {
        read: F,
        grace: Duration,
        pieces: Cut,
        others: Option<Cut>,
    }

    impl<F: FnMut(&[f32]) -> Result<String> + Send> Engine for Does<F> {
        fn name(&self) -> &str {
            "does"
        }
        fn pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
            (self.pieces)(sound, speech)
        }
        fn other_pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Option<Vec<Vec<f32>>> {
            self.others.map(|cut| cut(sound, speech))
        }
        fn in_parts(&self) -> bool {
            self.others.is_some()
        }
        fn read(&mut self, piece: &[f32]) -> Result<String> {
            (self.read)(piece)
        }
        fn hear(&mut self, phrase: &[f32]) -> Result<Said> {
            (self.read)(phrase).map(Said::plain)
        }
        fn patience(&self, sound: Duration) -> Duration {
            self.grace + 3 * sound
        }
    }

    /// One that reads `pieces`, and `others` if it has them: then it reads a yap in parts, too.
    fn cuts(
        grace: Duration,
        (pieces, others): (Cut, Option<Cut>),
        read: impl FnMut(&[f32]) -> Result<String> + Send + 'static,
    ) -> Transcriber {
        Transcriber::new(Box::new(Does {
            read,
            grace,
            pieces,
            others,
        }))
    }

    fn does(
        grace: Duration,
        read: impl FnMut(&[f32]) -> Result<String> + Send + 'static,
    ) -> Transcriber {
        cuts(grace, (closed_up, None), read)
    }

    type Seen = Arc<Mutex<Vec<usize>>>;

    /// Holds each read until the test lets it go, and says how much sound it was given.
    fn held(grace: Duration) -> (Transcriber, Seen, Sender<()>) {
        let seen = Seen::default();
        let (release, gate) = channel();
        let log = seen.clone();
        let t = does(grace, move |sound| {
            log.lock().unwrap().push(sound.len());
            gate.recv().map_err(|_| Error::new("released"))?;
            Ok(sound.len().to_string())
        });
        (t, seen, release)
    }

    fn wait_for_reads(seen: &Seen, n: usize) {
        let start = Instant::now();
        while seen.lock().unwrap().len() < n {
            assert!(start.elapsed() < CEILING, "the worker never read {n} times");
            std::thread::yield_now();
        }
    }

    /// The next guess the pop-up is given.
    fn next_guess(t: &mut Transcriber) -> String {
        let start = Instant::now();
        loop {
            if let [word, ..] = t.collect(0).tentative.as_slice() {
                return word.text.clone();
            }
            assert!(start.elapsed() < CEILING, "the preview never came");
            std::thread::yield_now();
        }
    }

    fn tone(ms: usize, amp: f32) -> Vec<f32> {
        (0..ms * 16).map(|i| amp * (i as f32 * 0.3).sin()).collect()
    }

    /// A yap of 400 ms of speech with quiet around it, and where the judge heard speech.
    fn short_yap() -> (Vec<f32>, Vec<Range<usize>>) {
        let sound = [tone(2000, 0.001), tone(400, 0.14), tone(3000, 0.001)].concat();
        let speech = judged(&sound);
        assert_eq!(speech.len(), 1);
        (sound, speech)
    }

    fn judged(sound: &[f32]) -> Vec<Range<usize>> {
        let mut phrases = Phrases::default();
        phrases.push(sound, false);
        phrases.ended().speech
    }

    /// A yap of which no part was over before its end.
    fn undivided(speech: Vec<Range<usize>>) -> Spans {
        Spans {
            speech,
            ..Default::default()
        }
    }

    fn finish(t: &mut Transcriber, sound: Vec<f32>, speech: Vec<Range<usize>>) -> Reading {
        t.finish(sound, undivided(speech))
    }

    fn final_job(sound: Vec<f32>, speech: Vec<Range<usize>>) -> (Job, Receiver<Answer>) {
        let (reply, answer) = channel();
        let yap = Yap {
            spans: undivided(speech),
            sound,
            ended: Instant::now(),
            short: false,
        };
        (Job::Final(yap, reply), answer)
    }

    #[test]
    fn a_transcriber_whose_model_hangs_is_dropped_without_waiting_for_it() {
        let started = Arc::new(AtomicBool::new(false));
        let flag = started.clone();
        let t = does(SHORT, move |_| {
            flag.store(true, Ordering::Relaxed);
            loop {
                std::thread::park();
            }
        });
        t.send(Job::Open(0, vec![0.0; 1600], true)).unwrap();
        let begun = Instant::now();
        while !started.load(Ordering::Relaxed) {
            assert!(begun.elapsed() < CEILING, "the worker never read");
            std::thread::yield_now();
        }
        drop_in_time(t);
    }

    /// A reload frees the engine and loads the next: it must not wait for a model that never ends.
    fn drop_in_time(t: Transcriber) {
        let (done, back) = channel();
        std::thread::spawn(move || {
            drop(t);
            let _ = done.send(());
        });
        back.recv_timeout(CEILING)
            .expect("dropping the transcriber waits for a hung model for ever");
    }

    #[test]
    fn a_yap_that_reads_empty_types_nothing_and_is_a_problem_whatever_the_previews_said() {
        let previews = ["Okay.".to_string(), String::new(), "there".to_string()];
        let said = |text: &str| Reading {
            text: text.into(),
            ..Default::default()
        };
        let reading = settled(Ok(said("")), &previews);
        assert_eq!(reading.text, "");
        assert!(reading.problem.is_some_and(|p| p.0.contains("no words")));
        assert_eq!(settled(Ok(said("hi")), &previews), said("hi"));
        // One that failed gives the preview's words.
        let reading = settled(Err(Error::new("out of memory")), &previews);
        assert_eq!(reading.text, "Okay. there");
        assert!(reading.problem.is_some_and(|p| p.0.contains("memory")));
    }

    #[test]
    fn a_guess_never_queues_behind_a_guess() {
        let (mut t, seen, release) = held(CEILING);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // Three more guesses while the first is being read: only the newest is read after it.
        for len in [2000, 3000, 4000] {
            t.send(Job::Open(0, vec![0.0; len], true)).unwrap();
        }
        release.send(()).unwrap();
        wait_for_reads(&seen, 2);
        assert_eq!(next_guess(&mut t), "1000");
        release.send(()).unwrap();
        assert_eq!(next_guess(&mut t), "4000", "the newest is the one shown");
        assert_eq!(*seen.lock().unwrap(), [1000, 4000]);
    }

    #[test]
    fn a_phrase_whose_last_guess_had_the_same_sound_is_not_read_again() {
        let (mut t, seen, release) = held(CEILING);
        for _ in 0..4 {
            release.send(()).unwrap();
        }
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Sealed(0, vec![0.0; 1000])).unwrap();
        // Another phrase of the same length, and one that went on after its guess, are read.
        t.send(Job::Sealed(1, vec![0.0; 1000])).unwrap();
        t.send(Job::Sealed(2, vec![0.0; 2000])).unwrap();
        wait_for_reads(&seen, 3);
        let (job, answer) = final_job(vec![0.0; 500], vec![0..250, 250..500]);
        t.send(job).unwrap();
        answer.recv_timeout(CEILING).unwrap().0.unwrap();
        assert_eq!(*seen.lock().unwrap(), [1000, 1000, 2000, 500]);
        let sure: Vec<String> = t.collect(3).sure.into_iter().map(|w| w.text).collect();
        assert_eq!(sure, ["1000", "1000", "2000"]);
    }

    /// Reads for so long, and says what it was asked.
    struct Takes(Duration, Seen);

    impl Engine for Takes {
        fn name(&self) -> &str {
            "takes"
        }
        fn read(&mut self, piece: &[f32]) -> Result<String> {
            self.1.lock().unwrap().push(piece.len());
            std::thread::sleep(self.0);
            Ok("one two".into())
        }
        fn hear(&mut self, phrase: &[f32]) -> Result<Said> {
            self.read(phrase).map(Said::plain)
        }
    }

    /// A worker whose last read has just ended and took this long.
    fn after_a_read_of(took: Duration, engine: Takes) -> (Worker, Receiver<Heard>) {
        let (out, heard) = channel();
        let worker = Worker {
            engine: Box::new(engine),
            out,
            trace: false,
            parts: VecDeque::new(),
            left: None,
            texts: HashMap::new(),
            sealed: VecDeque::new(),
            open: None,
            last: None,
            held: Vec::new(),
            took,
            ended: Instant::now(),
            yap: 0,
            deadline: Deadline::default(),
        };
        (worker, heard)
    }

    /// What is fed of `sound` that comes in 20 ms at a time.
    fn fed(sound: &[f32]) -> (Phrases, Vec<Job>) {
        let (jobs, sent) = channel();
        let mut t = does(CEILING, |_| Ok(String::new()));
        t.jobs = Some(jobs);
        let mut phrases = Phrases::shown();
        for chunk in sound.chunks(320) {
            phrases.push(chunk, false);
            t.feed(&phrases, &sound[..phrases.pushed()]);
        }
        (phrases, sent.try_iter().collect())
    }

    const HOUR: Duration = Duration::from_secs(3600);

    #[test]
    fn a_slow_engine_leaves_a_guess_waiting_and_never_a_phrase_or_the_final_reading() {
        for phrase in [true, false] {
            let seen = Seen::default();
            let (worker, _heard) = after_a_read_of(HOUR, Takes(Duration::ZERO, seen.clone()));
            let (jobs, taken) = channel();
            let thread = std::thread::spawn(move || worker.run(taken));
            jobs.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            assert!(seen.lock().unwrap().is_empty(), "the guess has to wait");
            if phrase {
                jobs.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
            } else {
                let (job, answer) = final_job(vec![0.0; 2000], vec![0..1000, 1000..2000]);
                jobs.send(job).unwrap();
                let (read, _) = answer.recv_timeout(CEILING).expect("it rests for an hour");
                read.unwrap();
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
        let words = |ms| [tone(ms, 0.14), tone(300, 0.001)].concat();
        let long = tone(1000, 0.001);
        let sound = [&long, &words(1700), &words(900), &long, &words(1300), &long];
        let (_, sent) = fed(&sound.map(|part| part.as_slice()).concat());
        // What is read of it: all but a sound that its last guess had.
        let (mut before, mut want) = ((usize::MAX, 0), Vec::new());
        let seen = Seen::default();
        let t = Transcriber::new(Box::new(Takes(Duration::from_millis(60), seen.clone())));
        for job in sent {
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
            let sound = [tone(300, 0.001), tone(ms, 0.14), tone(400, 0.001)].concat();
            let (phrases, sent) = fed(&sound);
            let whole = phrases.open().expect("the phrase is open").len();
            let guesses: Vec<(usize, bool)> = sent
                .iter()
                .filter_map(|job| match job {
                    Job::Open(_, pcm, paused) => Some((pcm.len(), *paused)),
                    _ => None,
                })
                .collect();
            let told: Vec<_> = guesses.iter().filter(|(_, paused)| *paused).collect();
            assert_eq!(told, [&(whole, true)], "{ms} ms of speech: {guesses:?}");
        }
    }

    #[test]
    fn a_guess_of_the_same_sound_shows_its_last_word_and_is_not_read_again() {
        let (mut t, seen, release) = held(CEILING);
        release.send(()).unwrap();
        t.send(Job::Open(0, vec![0.0; 1000], false)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        assert_eq!(next_guess(&mut t), "1000");
        assert_eq!(*seen.lock().unwrap(), [1000]);
    }

    #[test]
    fn a_phrase_is_shown_together_with_the_guess_for_what_follows_it() {
        let (mut t, seen, release) = held(CEILING);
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
        let (mut t, seen, release) = held(CEILING);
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
        let (t, seen, release) = held(CEILING);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // Queued behind the read in progress: the phrase and the guess that wait are dropped.
        t.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
        t.send(Job::Open(1, vec![0.0; 3000], true)).unwrap();
        let (job, answer) = final_job(vec![0.0; 500], vec![0..250, 250..500]);
        t.send(job).unwrap();
        release.send(()).unwrap();
        release.send(()).unwrap();
        let (read, _) = answer.recv_timeout(CEILING).unwrap();
        assert_eq!(read.unwrap().text, "500");
        assert_eq!(*seen.lock().unwrap(), [1000, 500]);
    }

    #[test]
    fn the_engine_forgets_a_yap_once_its_words_are_told_and_one_that_is_dropped() {
        struct Forgets(Sender<()>);
        impl Engine for Forgets {
            fn name(&self) -> &str {
                "forgets"
            }
            fn read(&mut self, _: &[f32]) -> Result<String> {
                Ok("some words".into())
            }
            fn forget(&mut self) {
                let _ = self.0.send(());
            }
        }
        let (forgot, forgets) = channel();
        let mut t = Transcriber::new(Box::new(Forgets(forgot)));
        let (sound, speech) = two_phrases();
        assert_eq!(t.finish(sound, undivided(speech)).text, "some words");
        forgets.recv_timeout(CEILING).unwrap();
        t.finish(Vec::new(), Spans::default());
        forgets.recv_timeout(CEILING).unwrap();
        assert!(forgets.try_recv().is_err(), "once each");
    }

    #[test]
    fn a_model_that_hangs_while_it_forgets_holds_up_neither_the_next_yap_nor_the_way_out() {
        struct Hangs(Sender<()>);
        impl Engine for Hangs {
            fn name(&self) -> &str {
                "hangs"
            }
            fn read(&mut self, _: &[f32]) -> Result<String> {
                Ok("some words".into())
            }
            fn forget(&mut self) {
                let _ = self.0.send(());
                loop {
                    std::thread::park();
                }
            }
            fn patience(&self, sound: Duration) -> Duration {
                if sound.is_zero() { SHORT } else { 2 * CEILING }
            }
        }
        // After a yap whose words were told, and after one without any.
        for spoke in [true, false] {
            let hung = || {
                let (forgets, begun) = channel();
                let mut t = Transcriber::new(Box::new(Hangs(forgets)));
                if spoke {
                    let (sound, speech) = two_phrases();
                    assert_eq!(finish(&mut t, sound, speech).text, "some words");
                } else {
                    t.finish(Vec::new(), Spans::default());
                }
                begun.recv_timeout(CEILING).unwrap();
                assert!(!t.died());
                t
            };
            let (reading, died) = finish_in_time(hung(), two_phrases());
            assert!(reading.problem.is_some());
            assert!(died, "the core makes a new engine");
            drop_in_time(hung());
        }
    }

    #[test]
    fn a_model_that_reads_at_half_real_time_is_not_taken_for_hung() {
        struct Slow;
        impl Engine for Slow {
            fn name(&self) -> &str {
                "slow"
            }
            fn read(&mut self, piece: &[f32]) -> Result<String> {
                std::thread::sleep(2 * length(piece.len()));
                Ok("slow words".into())
            }
        }
        let mut t = Transcriber::new(Box::new(Slow));
        let sound = [tone(300, 0.001), tone(3000, 0.14)].concat();
        let speech = judged(&sound);
        let reading = finish(&mut t, sound, speech);
        assert_eq!(
            (reading.text.as_str(), reading.problem),
            ("slow words", None)
        );
        assert!(!t.died());
    }

    #[test]
    fn a_yap_with_no_speech_waits_for_no_guess_and_the_guess_is_forgotten() {
        let (mut t, seen, release) = held(SHORT);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        // "Hear me" ends while the guess is still held: a final reading queued behind it would
        // wait out the grace and take the engine for dead.
        assert_eq!(t.finish(Vec::new(), Spans::default()), Reading::default());
        assert!(!t.died());
        // The guess finishes after its yap ended: it is not shown in the next one.
        t.send(Job::Open(0, vec![0.0; 2000], true)).unwrap();
        release.send(()).unwrap();
        release.send(()).unwrap();
        assert_eq!(next_guess(&mut t), "2000");
    }

    /// Half a second of speech, in two phrases.
    fn two_phrases() -> (Vec<f32>, Vec<Range<usize>>) {
        (tone(500, 0.14), vec![0..4000, 4000..8000])
    }

    #[test]
    fn a_final_reading_behind_a_long_guess_is_not_taken_for_hung() {
        // The guess, of a minute, is held for longer than the bound of the final reading (the grace and
        // three times its sound) and let go within its own. Nothing here asserts how long a read takes.
        let guess = 60 * SAMPLE_RATE as usize;
        let (mut t, seen, release) = held(SHORT);
        t.send(Job::Open(0, vec![0.0; guess], true)).unwrap();
        wait_for_reads(&seen, 1);
        let (sound, speech) = two_phrases();
        let bound = SHORT + 3 * length(sound.len());
        std::thread::spawn(move || {
            std::thread::sleep(2 * bound);
            let _ = release.send(());
            let _ = release.send(());
        });
        let reading = finish(&mut t, sound, speech);
        assert_eq!((reading.text.as_str(), reading.problem), ("8000", None));
        assert!(!t.died());
    }

    /// `finish` on a thread of its own: a bound that is gone makes the test fail after `CEILING`
    /// instead of hanging with it. Returns the reading and whether the engine was taken for dead.
    fn finish_in_time(
        mut t: Transcriber,
        (sound, speech): (Vec<f32>, Vec<Range<usize>>),
    ) -> (Reading, bool) {
        let (done, finished) = channel();
        std::thread::spawn(move || {
            let reading = finish(&mut t, sound, speech);
            let _ = done.send((reading, t.died()));
        });
        finished
            .recv_timeout(CEILING)
            .expect("finish never came back: nothing bounds the read")
    }

    #[test]
    fn a_read_held_past_its_own_bound_is_taken_for_hung() {
        // Never let go: `finish` returns once the final read's own bound has passed.
        let (t, _, _release) = held(SHORT);
        let (reading, died) = finish_in_time(t, two_phrases());
        assert!(reading.problem.is_some());
        assert!(died);
    }

    #[test]
    fn a_long_yap_read_in_pieces_is_taken_for_hung_after_the_bound_of_one_piece() {
        // 10 s in pieces of 100 ms: the bound of one is 0.4 s, one of all of them would be 30 s.
        let speech = (0..100).map(|i| i * 1600..(i + 1) * 1600).collect();
        let (_release, gate) = channel::<()>();
        let t = cuts(SHORT, (spans, None), move |_| {
            gate.recv().map_err(|_| Error::new("released"))?;
            Ok(String::new())
        });
        assert!(finish_in_time(t, (vec![0.1; 160_000], speech)).1);
    }

    #[test]
    fn a_guess_held_past_its_own_bound_is_taken_for_hung_when_the_final_waits_behind_it() {
        // The guess never ends, so the final reading never starts: the guess's bound is the one
        // that runs out, and the engine is taken for dead with the preview's words as the fallback.
        let (t, seen, _release) = held(SHORT);
        t.send(Job::Open(0, vec![0.0; 1000], true)).unwrap();
        wait_for_reads(&seen, 1);
        let (reading, died) = finish_in_time(t, two_phrases());
        assert!(reading.problem.is_some());
        assert!(died);
        assert_eq!(*seen.lock().unwrap(), [1000], "the final was never read");
    }

    #[test]
    fn a_short_yap_is_read_amid_silence_too_and_the_next_one_is_previewed_as_ever() {
        let (sound, speech) = short_yap();
        let len = sound.len();
        for (amid, typed) in [
            (Ok(" ..."), ""),
            (Ok("Oh yeah."), "Yeah."),
            (Err(Error::new("broken")), "Yeah."),
        ] {
            let mut t = cuts(CEILING, (whole, None), move |piece| {
                if piece.len() == len + 2 * AROUND {
                    return amid.clone().map(String::from);
                }
                Ok("Yeah.".into())
            });
            let reading = t.finish_short(sound.clone(), speech.clone());
            assert_eq!(reading.text, typed);
            assert_eq!(reading.problem, None);
            assert!(reading.times.again.is_some());
            // Both sides count the short yap once, or this guess would be taken for one of it.
            t.send(Job::Open(0, vec![0.0; 16_000], true)).unwrap();
            assert_eq!(next_guess(&mut t), "Yeah.");
        }
    }

    #[test]
    fn an_engine_that_wants_it_reads_the_whole_sound_and_nothing_if_nobody_spoke() {
        let given = Seen::default();
        let log = given.clone();
        let mut t = cuts(CEILING, (whole, Some(spans)), move |piece| {
            log.lock().unwrap().push(piece.len());
            Ok("words".into())
        });
        let (sound, speech) = short_yap();
        let len = sound.len();
        let reading = finish(&mut t, sound, speech);
        assert_eq!((reading.text.as_str(), reading.problem), ("words", None));
        let quiet = tone(3000, 0.001);
        let nobody = judged(&quiet);
        assert_eq!(finish(&mut t, quiet, nobody), Reading::default());
        assert_eq!(*given.lock().unwrap(), [len]);
    }

    /// What a model writes that is stuck in a loop.
    fn stuck() -> Result<String> {
        Ok("I don't have a computer. ".repeat(40))
    }

    const CHECK: &str = "Check the words: not all was made out";

    /// Show the pop-up a guess, which every engine here hears in 100 samples.
    fn guess(t: &mut Transcriber) {
        t.send(Job::Open(0, vec![0.0; 100], true)).unwrap();
        assert_eq!(next_guess(t), "guessed");
    }

    #[test]
    fn a_whole_sound_that_fails_or_is_nonsense_is_read_by_its_phrases_then_the_preview_stands_in() {
        type Flaw = fn() -> Result<String>;
        let flaws: [(Flaw, &str); 2] = [
            (|| Err(Error::new("the output repeats")), "output repeats"),
            (stuck, "nonsense"),
        ];
        for (flaw, why) in flaws {
            for (again, preview, text, said) in [
                (true, true, "a phrase a phrase", CHECK),
                (false, true, "guessed", CHECK),
                (false, false, "", "Could not make out what was said"),
            ] {
                let read = move |piece: &[f32]| match piece.len() {
                    100 => Ok("guessed".into()),
                    4000 if again => Ok("a phrase".into()),
                    _ => flaw(),
                };
                let mut t = cuts(CEILING, (whole, Some(spans)), read);
                if preview {
                    guess(&mut t);
                }
                let (sound, speech) = two_phrases();
                let reading = finish(&mut t, sound, speech);
                assert_eq!(reading.text, text);
                let error = reading.problem.unwrap();
                assert!(error.0.contains(why), "{error}");
                assert_eq!(error.plain(), said);
                // The next yap's preview is not taken for this one's.
                guess(&mut t);
            }
        }
    }

    #[test]
    fn more_words_than_fit_into_one_piece_are_nonsense_however_long_the_yap_is() {
        for others in [Some(spans as Cut), None] {
            let words: Vec<String> = (0..20).map(|n| n.to_string()).collect();
            let fast = words.join(" ");
            let mut t = cuts(CEILING, (spans, others), move |piece| match piece.len() {
                16_000 => Ok(fast.clone()),
                _ => Ok("words".into()),
            });
            let speech = vec![0..16_000, 16_000..320_000];
            let yap = undivided(speech);
            let problem = t.finish(vec![0.1; 320_000], yap).problem.unwrap();
            assert!(problem.0.contains("nonsense"), "{problem}");
        }
    }

    #[test]
    fn a_broken_character_in_a_short_piece_is_a_slip_if_the_whole_text_is_long() {
        let words: Vec<String> = (0..30).map(|n| n.to_string()).collect();
        for (rest, slip) in [(words.join(" "), true), ("and so on".into(), false)] {
            for others in [Some(spans as Cut), None] {
                let text = rest.clone();
                let mut t = cuts(CEILING, (spans, others), move |piece| match piece.len() {
                    16_000 => Ok("the caf\u{fffd} there".into()),
                    _ => Ok(text.clone()),
                });
                let yap = undivided(vec![0..16_000, 16_000..320_000]);
                let reading = t.finish(vec![0.1; 320_000], yap);
                assert_eq!(reading.problem.is_none(), slip, "{reading:?}");
            }
        }
    }

    /// Reads a sound as its length, one part of 2000 not the first time; and says what it was asked.
    fn in_parts() -> (Transcriber, Seen, Sender<()>) {
        let seen = Seen::default();
        let (release, gate) = channel();
        let log = seen.clone();
        let t = cuts(CEILING, (spans, Some(spans)), move |sound| {
            let again = log.lock().unwrap().contains(&sound.len());
            log.lock().unwrap().push(sound.len());
            gate.recv().map_err(|_| Error::new("released"))?;
            match sound.len() {
                2000 if !again => Err(Error::new("out of memory")),
                len => Ok(len.to_string()),
            }
        });
        (t, seen, release)
    }

    /// Parts of 1000, 2000 and 3000 samples; the first two are over while the yap goes on.
    fn three_parts(t: &Transcriber) -> (Vec<f32>, Spans) {
        let speech = vec![0..1000, 1000..3000, 3000..6000];
        let parts = speech[..2].to_vec();
        for part in &parts {
            t.send(Job::Part(part.clone(), vec![0.1; part.len()]))
                .unwrap();
        }
        let spans = Spans {
            speech,
            parts,
            rest: 3000,
            sounded: 6000,
        };
        (vec![0.1; 6000], spans)
    }

    #[test]
    fn parts_read_while_the_yap_goes_on_are_not_read_again_but_for_one_that_failed() {
        let (mut t, seen, release) = in_parts();
        let (sound, spans) = three_parts(&t);
        for _ in 0..4 {
            release.send(()).unwrap();
        }
        wait_for_reads(&seen, 2);
        let reading = t.finish(sound, spans);
        assert_eq!(reading.text, "1000 2000 3000");
        assert_eq!(reading.problem, None);
        assert_eq!(*seen.lock().unwrap(), [1000, 2000, 2000, 3000]);
    }

    #[test]
    fn a_part_without_words_is_read_once_more_and_if_none_come_that_is_said() {
        for (second, text) in [("two", "1000 two 3000"), ("", "1000 3000")] {
            let seen = Seen::default();
            let log = seen.clone();
            let mut t = cuts(CEILING, (spans, Some(spans)), move |sound| {
                let again = log.lock().unwrap().contains(&sound.len());
                log.lock().unwrap().push(sound.len());
                Ok(match sound.len() {
                    2000 if again => second.into(),
                    2000 => String::new(),
                    len => len.to_string(),
                })
            });
            let (sound, yap) = three_parts(&t);
            wait_for_reads(&seen, 2);
            let reading = t.finish(sound, yap);
            assert_eq!(reading.text, text);
            assert_eq!(reading.problem.is_some(), second.is_empty());
            assert_eq!(*seen.lock().unwrap(), [1000, 2000, 2000, 3000]);
        }
    }

    #[test]
    fn an_end_without_words_is_told_after_parts_and_a_yap_without_any_as_ever() {
        let mut t = cuts(CEILING, (spans, Some(spans)), |sound| {
            Ok(match sound.len() {
                3000 => String::new(),
                len => len.to_string(),
            })
        });
        let (sound, yap) = three_parts(&t);
        let reading = t.finish(sound, yap);
        assert_eq!(reading.text, "1000 2000");
        assert_eq!(reading.problem.unwrap().plain(), CHECK);
        let one = std::iter::once(0..3000).collect();
        let reading = finish(&mut t, vec![0.1; 3000], one);
        assert_eq!(reading.text, "");
        assert_eq!(reading.problem.unwrap().0, NOTHING);
    }

    #[test]
    fn a_part_that_is_read_as_the_yap_ends_is_waited_for_and_one_that_waits_is_read_then() {
        let (mut t, seen, release) = in_parts();
        let (sound, spans) = three_parts(&t);
        wait_for_reads(&seen, 1);
        let end = std::thread::spawn(move || t.finish(sound, spans));
        std::thread::sleep(Duration::from_millis(50)); // the yap ends while the first is read
        for _ in 0..5 {
            release.send(()).unwrap();
        }
        let reading = end.join().unwrap();
        // The second fails at the end: the speech is read again, as it is for any failure there.
        assert_eq!(reading.text, "1000 2000 3000");
        let seen = seen.lock().unwrap();
        assert_eq!(*seen, [1000, 2000, 1000, 2000, 3000]);
    }

    #[test]
    fn a_part_is_read_ahead_of_the_preview_and_forgotten_with_its_yap() {
        let (mut t, seen, release) = in_parts();
        t.send(Job::Open(0, vec![0.0; 100], true)).unwrap();
        wait_for_reads(&seen, 1);
        t.send(Job::Sealed(0, vec![0.0; 200])).unwrap();
        t.send(Job::Part(0..1000, vec![0.1; 1000])).unwrap();
        for _ in 0..4 {
            release.send(()).unwrap();
        }
        wait_for_reads(&seen, 3);
        assert_eq!(*seen.lock().unwrap(), [100, 1000, 200]);
        t.finish(Vec::new(), Spans::default());
        let one = std::iter::once(0..1000).collect::<Vec<_>>();
        let reading = finish(&mut t, vec![0.1; 1000], one);
        assert_eq!(reading.text, "1000");
        assert_eq!(*seen.lock().unwrap(), [100, 1000, 200, 1000]);
    }

    /// The spans of a yap that has no parts and one phrase, of 1000 samples, and whose last sound ends there.
    fn sounded(end: usize) -> Spans {
        Spans {
            sounded: end,
            ..undivided(std::iter::once(0..1000).collect())
        }
    }

    fn hand_over(t: &Transcriber, len: usize) {
        t.send(Job::Left(0..len, vec![0.1; len])).unwrap();
    }

    #[test]
    fn what_was_read_in_a_quiet_is_typed_if_nothing_sounded_after_that() {
        for (quiets, last, text) in [
            (vec![3000], 3000, "3000"),
            (vec![3000], 3001, "1000"),
            (vec![3000, 5000], 3001, "5000"),
        ] {
            let (mut t, seen, release) = in_parts();
            for (n, len) in quiets.iter().enumerate() {
                release.send(()).unwrap();
                hand_over(&t, *len);
                wait_for_reads(&seen, n + 1);
            }
            release.send(()).unwrap();
            let reading = t.finish(vec![0.1; 6000], sounded(last));
            assert_eq!((reading.text.as_str(), reading.problem), (text, None));
            let again = usize::from(text == "1000");
            assert_eq!(seen.lock().unwrap().len(), quiets.len() + again);
        }
    }

    #[test]
    fn the_tap_waits_for_the_quiet_that_is_being_read() {
        let (mut t, seen, release) = in_parts();
        hand_over(&t, 3000);
        wait_for_reads(&seen, 1);
        let end = std::thread::spawn(move || t.finish(vec![0.1; 6000], sounded(1000)));
        std::thread::sleep(Duration::from_millis(50)); // the yap ends while it is read
        release.send(()).unwrap();
        assert_eq!(end.join().unwrap().text, "3000");
        assert_eq!(*seen.lock().unwrap(), [3000]);
    }

    #[test]
    fn of_the_quiets_that_wait_the_newest_is_read_and_none_once_the_yap_is_over() {
        for (over, read) in [(false, vec![100, 4000, 200]), (true, vec![100, 200])] {
            let (mut t, seen, release) = in_parts();
            t.send(Job::Part(0..100, vec![0.1; 100])).unwrap();
            wait_for_reads(&seen, 1);
            hand_over(&t, 3000);
            hand_over(&t, 4000);
            if over {
                t.finish(Vec::new(), Spans::default());
            }
            // What is said next.
            t.send(Job::Open(0, vec![0.0; 200], true)).unwrap();
            for _ in &read {
                release.send(()).unwrap();
            }
            wait_for_reads(&seen, read.len());
            assert_eq!(*seen.lock().unwrap(), read);
        }
    }

    #[test]
    fn a_slow_engine_reads_nothing_early_or_the_tap_would_wait_for_it() {
        for (ms, early) in [(300, true), (310, false)] {
            let took = Duration::from_millis(ms);
            let (mut worker, _heard) = after_a_read_of(took, Takes(took, Arc::default()));
            worker.take(Job::Left(0..1000, vec![0.0; 1000]));
            assert_eq!(worker.left.is_some(), early, "{ms} ms");
        }
    }

    /// What is left of a yap each time it is handed over while the yap goes on: from where to where, in ms.
    fn handed_over(sound: &[f32]) -> Vec<(usize, usize)> {
        let (jobs, sent) = channel();
        let (mut t, ..) = in_parts();
        t.jobs = Some(jobs);
        let mut phrases = Phrases::default();
        for chunk in sound.chunks(320) {
            phrases.push(chunk, false);
            t.read_ahead(&phrases, &sound[..phrases.pushed()]);
        }
        let mut left = Vec::new();
        for job in sent.try_iter() {
            if let Job::Left(place, pcm) = job {
                assert!(pcm == sound[place.clone()]);
                left.push((place.start / 16, place.end / 16));
            }
        }
        left
    }

    #[test]
    fn what_is_left_of_a_yap_is_handed_over_once_in_each_quiet_if_it_is_one_piece() {
        let quiet = |ms| tone(ms, 0.001);
        let said = [quiet(300), tone(3000, 0.14), quiet(1500)].concat();
        let sound = [said, tone(500, 0.14), quiet(900)].concat();
        assert_eq!(handed_over(&sound), [(0, 3800), (0, 5800)]);
        // A soft sound after 33 s of talk: all of it has to be read again, 35.3 s when it is quiet.
        let talk = [tone(960, 0.14), quiet(40)].concat().repeat(33);
        let end = [quiet(1400), tone(140, 0.0024), quiet(900)].concat();
        assert!(handed_over(&[quiet(300), talk, end].concat()).is_empty());
    }

    #[test]
    fn a_flawed_text_that_can_only_be_read_the_same_way_again_is_typed_and_read_once() {
        for flawed in ["one bad \u{fffd} spot".to_string(), stuck().unwrap()] {
            for preview in [true, false] {
                let (reads, text) = (Seen::default(), flawed.clone());
                let log = reads.clone();
                let mut t = does(CEILING, move |piece| {
                    if piece.len() == 100 {
                        return Ok("guessed".into());
                    }
                    log.lock().unwrap().push(piece.len());
                    Ok(text.clone())
                });
                if preview {
                    guess(&mut t);
                }
                let (sound, speech) = two_phrases();
                let reading = finish(&mut t, sound, speech);
                assert_eq!(reading.text, flawed);
                assert_eq!(reading.problem.unwrap().plain(), CHECK);
                assert_eq!(*reads.lock().unwrap(), [8000]);
            }
        }
    }

    #[test]
    fn an_engine_with_nothing_else_to_read_that_fails_is_not_asked_again() {
        let (mut t, seen, release) = held(CEILING);
        drop(release);
        let (sound, speech) = short_yap();
        let reading = finish(&mut t, sound, speech);
        assert_eq!(reading.problem.unwrap().0, "released");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_preview_that_is_nonsense_is_not_shown() {
        let mut t = does(CEILING, |sound| match sound.len() {
            100 => stuck(),
            _ => Ok("words".into()),
        });
        t.send(Job::Sealed(0, vec![0.0; 100])).unwrap();
        t.send(Job::Sealed(1, vec![0.0; 200])).unwrap();
        let begun = Instant::now();
        let mut sure = Vec::new();
        while sure.is_empty() {
            assert!(begun.elapsed() < CEILING, "the preview never came");
            sure = t.collect(2).sure;
        }
        let texts: Vec<_> = sure.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["words"]);
    }

    const READ: Duration = Duration::from_millis(10);

    /// Reads for `READ`, half of it each in its encoder and its decoder, once the test lets it go.
    struct Tells(Receiver<()>);

    impl Engine for Tells {
        fn name(&self) -> &str {
            "tells"
        }
        fn pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
            spans(sound, speech)
        }
        fn read(&mut self, _: &[f32]) -> Result<String> {
            self.0.recv().map_err(|_| Error::new("released"))?;
            std::thread::sleep(READ);
            Ok("secret".into())
        }
        fn hear(&mut self, phrase: &[f32]) -> Result<Said> {
            self.read(phrase).map(Said::plain)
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
        while t.deadline.lock().unwrap().is_none() {
            std::thread::yield_now();
        }
        let ended = Instant::now();
        let (job, answer) = final_job(vec![0.0; 24000], vec![0..8000, 16000..24000]);
        t.send(job).unwrap();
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
        assert_eq!((times.encode, times.decode), (READ, READ), "both pieces");
        let shown = Times {
            read: Duration::from_millis(972),
            wait: Duration::from_millis(464),
            ..times
        };
        assert_eq!(
            shown.to_string(),
            "sound 1.50 s, wait 464 ms, read 972 ms (encode 10, decode 10)"
        );
        let again = Some(Duration::from_millis(51));
        let shown = Times { again, ..shown }.to_string();
        assert!(shown.ends_with("decode 10), read again 51 ms"), "{shown}");
    }
}
