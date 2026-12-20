//! The transcriber: the worker thread that owns the engine, and what the core needs around it.
//! `feed` never waits on a read. A sealed phrase is read once, for the pop-up, and never dropped;
//! the open piece is only a guess, which a newer one replaces if it has not started, so the
//! preview never queues behind itself; the final reading goes ahead of both.

use super::said::measure_refresh;
use super::{Engine, Reading, Said, Words};
use crate::capture::SAMPLE_RATE;
use crate::phrase::{self, Phrases};
use crate::{Error, Result};
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// A guess is made after this much new audio in the open piece.
const GUESS_EVERY: usize = SAMPLE_RATE as usize * 8 / 10;
/// The final reading takes at most this much audio at once (Whisper's own window is 30 s).
const WINDOW: usize = SAMPLE_RATE as usize * 30;
/// A read of a local model is given this long, plus `SLOWEST` times its audio, before it is taken
/// for hung, each read by its own length: a final reading that waits behind a guess is judged only
/// once it runs. The bound is sized to catch a hang, not a slow read: Whisper on a CPU can read
/// slower than real time and must not be cut. A server engine bounds itself
/// (`endpoint.timeout_secs`) and is not timed.
const GRACE: Duration = Duration::from_secs(10);
const SLOWEST: u64 = 3;
const DIED: &str = "the model thread died or hung";
const NOTHING: &str = "it heard no words in what was said";

enum Job {
    Sealed(usize, Vec<f32>),
    Open(usize, Vec<f32>),
    /// The windows of the final reading, answered in order.
    Final(Vec<Vec<f32>>, Sender<Vec<Result<String>>>),
    /// The yap ended with nothing to read: forget what waits, answer nothing.
    Reset,
}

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

/// How long a read of `samples` may take before it is taken for hung.
fn bound(grace: Duration, samples: usize) -> Duration {
    grace + Duration::from_micros(SLOWEST * samples as u64 * 1_000_000 / u64::from(SAMPLE_RATE))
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
    jobs: Option<Sender<Job>>,
    heard: Receiver<Heard>,
    thread: Option<JoinHandle<()>>,
    /// This yap, until `finish`: phrases handed over, the open piece's length at the last guess,
    /// and the preview's words per phrase (the fallback of a window that cannot be read).
    sent: usize,
    guessed: usize,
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
        let (jobs, job_rx) = channel();
        let (out, heard) = channel();
        let trace = std::env::var_os("TAPTOYAP_TRACE").is_some();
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
                yap: 0,
                grace,
                progress: seen,
            }
            .run(job_rx);
        });
        Transcriber {
            name,
            preview,
            jobs: Some(jobs),
            heard,
            thread: Some(thread),
            sent: 0,
            guessed: 0,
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

    /// Hand the worker what the phrase module has found since the last call, and return the words
    /// it has finished, for the pop-up. A preview that cannot be read shows nothing: the final
    /// reading is what reports a failing engine.
    pub fn feed(&mut self, phrases: &Phrases) -> Words {
        if !self.preview {
            return Words::default();
        }
        let sealed = phrases.sealed();
        for (slot, pcm) in sealed.iter().enumerate().skip(self.sent) {
            let _ = self.send(Job::Sealed(slot, pcm.clone()));
            self.guessed = 0;
        }
        self.sent = sealed.len();
        if let Some(open) = phrases.open()
            && open.len() >= self.guessed + GUESS_EVERY
        {
            let _ = self.send(Job::Open(sealed.len(), open.to_vec()));
            self.guessed = open.len();
        }
        self.collect(sealed.len())
    }

    /// The yap ended: read its speech in windows of at most 30 s cut between phrases. A window that
    /// cannot be read, or a worker that is gone or reads past its bound, gives the preview's words
    /// and a problem; such a worker is left behind (never joined) and read from no more. A yap
    /// with no speech reads nothing and waits for nothing, however long the guess in progress is;
    /// so ending "Hear me" does not notice an engine that is already hung, and the next yap with
    /// speech does.
    pub fn finish(&mut self, phrases: &mut Phrases) -> Reading {
        let speech = phrases.speech();
        let mut reading = Reading::default();
        if speech.is_empty() {
            self.died = self.send(Job::Reset).is_err();
        } else {
            let lens: Vec<usize> = speech.iter().map(Vec::len).collect();
            let spans = windows(&lens, if self.preview { WINDOW } else { usize::MAX });
            let audio = spans.iter().map(|s| speech[s.clone()].concat()).collect();
            let (reply, answer) = channel();
            let read = self
                .send(Job::Final(audio, reply))
                .ok()
                .and_then(|()| self.answer(&answer));
            self.died = read.is_none();
            // A preview that finished while the final reading waited is still the best fallback.
            self.collect(usize::MAX);
            reading = compose(&spans, read, &self.previews);
        }
        if self.died {
            // A hung model never ends its thread, and joining it would hang the core in its place.
            self.thread = None;
        }
        (self.sent, self.guessed) = (0, 0);
        self.previews.clear();
        self.yap += 1;
        reading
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

/// The windows' text; a window that failed (all, if `read` is `None`) gives its phrases' previews.
/// A yap whose speech reads as no words at all is a problem: the final reading is the authority
/// and nothing is typed, but it must not end as if all were well.
fn compose(
    spans: &[Range<usize>],
    read: Option<Vec<Result<String>>>,
    previews: &[String],
) -> Reading {
    let mut reading = Reading::default();
    for (i, span) in spans.iter().enumerate() {
        match read.as_ref().and_then(|r| r.get(i)) {
            Some(Ok(text)) => append(&mut reading.text, text),
            failed => {
                reading.problem.get_or_insert_with(|| match failed {
                    Some(Err(e)) => e.to_string(),
                    _ => DIED.to_string(),
                });
                for phrase in span.clone() {
                    append(&mut reading.text, previews.get(phrase).map_or("", |w| w));
                }
            }
        }
    }
    if !spans.is_empty() && reading.text.is_empty() {
        reading.problem.get_or_insert_with(|| NOTHING.to_string());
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
    open: Option<(usize, Vec<f32>)>,
    /// The previous preview reading of the piece being spoken, for the loudness of the words a
    /// model does not time.
    last: Option<Last>,
    /// The yaps whose end this worker has taken: what it reads and says belongs to this one.
    yap: u64,
    grace: Duration,
    progress: Arc<Progress>,
}

/// What the last preview reading of a piece was: which, how much audio it had, each word's loudness.
struct Last {
    slot: usize,
    len: usize,
    levels: Vec<Option<f32>>,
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
            let (slot, sure, pcm) = if let Some((slot, pcm)) = self.sealed.pop_front() {
                (slot, true, pcm)
            } else if let Some((slot, pcm)) = self.open.take() {
                (slot, false, pcm)
            } else {
                continue;
            };
            // A read that fails shows nothing: the phrase is read again at the end.
            if let Ok(mut said) = self.hear(&pcm, if sure { "phrase" } else { "guess" }) {
                self.measure(slot, &pcm, &mut said);
                if self.trace {
                    eprintln!("trace words {}", said.brief());
                }
                let _ = self.out.send(Heard {
                    slot,
                    sure,
                    said,
                    yap: self.yap,
                });
            }
        }
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Sealed(slot, pcm) => {
                self.sealed.push_back((slot, pcm));
                self.open = None; // the piece it was a guess for is this phrase now
            }
            Job::Open(slot, pcm) => self.open = Some((slot, pcm)),
            Job::Reset => {
                self.sealed.clear();
                self.open = None;
                self.last = None;
                self.yap += 1;
            }
            Job::Final(windows, reply) => {
                self.sealed.clear();
                self.open = None;
                self.last = None;
                self.yap += 1;
                let read = windows.iter().map(|w| self.read(w, "final")).collect();
                let _ = reply.send(read);
            }
        }
    }

    /// Each word's loudness: over its own span where the model timed the words, else per refresh,
    /// from the audio that came in since this piece was last read.
    fn measure(&mut self, slot: usize, pcm: &[f32], said: &mut Said) {
        if said.timed() {
            said.measure(pcm);
            return;
        }
        let (since, kept) = match &self.last {
            Some(l) if l.slot == slot && l.len <= pcm.len() => (l.len, l.levels.as_slice()),
            _ => (0, [].as_slice()),
        };
        measure_refresh(&mut said.words, pcm, since, kept);
        self.last = Some(Last {
            slot,
            len: pcm.len(),
            levels: said.words.iter().map(|w| w.level).collect(),
        });
    }

    /// Every call into the engine goes through here: it is inside the hang bound for `len`
    /// samples of audio, which is how the transcriber tells a slow read from a hung one. A call
    /// made any other way would be taken for hung after the grace (10 s), whatever its length.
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
        let said = self.timed(pcm.len(), |engine| engine.hear(pcm));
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
        t.send(Job::Open(0, vec![0.0; 1600])).unwrap();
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
        let span = 0..2;
        let spans = std::slice::from_ref(&span);
        let previews = ["Okay.".to_string(), "there".to_string()];
        let reading = compose(spans, Some(vec![Ok(String::new())]), &previews);
        assert_eq!(reading.text, "");
        assert!(reading.problem.is_some_and(|p| p.contains("no words")));
        // One window with words is all that is typed; an empty one beside it is not a problem.
        let two = [0..1, 1..2];
        let reading = compose(
            &two,
            Some(vec![Ok(String::new()), Ok("hi".into())]),
            &previews,
        );
        assert_eq!((reading.text.as_str(), reading.problem), ("hi", None));
        // A window that failed still gives the preview's words, as before.
        let failed = Some(vec![Err(Error::new("out of memory"))]);
        let reading = compose(spans, failed, &previews);
        assert_eq!(reading.text, "Okay. there");
        assert!(reading.problem.is_some_and(|p| p.contains("memory")));
        let reading = compose(&[], Some(Vec::new()), &[]);
        assert_eq!(reading, Reading::default(), "no speech, nothing to say");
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
        t.send(Job::Open(0, vec![0.0; 1000])).unwrap();
        wait_for_reads(&seen, 1);
        // Three more guesses while the first is being read: only the newest is read after it.
        for len in [2000, 3000, 4000] {
            t.send(Job::Open(0, vec![0.0; len])).unwrap();
        }
        release.send(()).unwrap();
        wait_for_reads(&seen, 2);
        release.send(()).unwrap();
        // The final reading is the last job: nothing is still waiting when it has come back.
        let (reply, answer) = channel();
        t.send(Job::Final(Vec::new(), reply)).unwrap();
        answer.recv_timeout(CEILING).unwrap();
        assert_eq!(*seen.lock().unwrap(), [1000, 4000]);
        assert_eq!(
            t.collect(0).tentative,
            [crate::transcribe::Word::plain("4000")],
            "the newest guess is the one shown"
        );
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
        t.send(Job::Open(0, vec![0.0; 1000])).unwrap();
        wait_for_reads(&seen, 1);
        // Queued behind the read in progress: the phrase and the guess that wait are dropped.
        t.send(Job::Sealed(0, vec![0.0; 2000])).unwrap();
        t.send(Job::Open(1, vec![0.0; 3000])).unwrap();
        let (reply, answer) = channel();
        t.send(Job::Final(vec![vec![0.0; 500]], reply)).unwrap();
        release.send(()).unwrap();
        release.send(()).unwrap();
        let read = answer.recv_timeout(CEILING).unwrap();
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
        let reading = t.finish(&mut phrases);
        assert_eq!(reading.text, "slow words");
        assert_eq!(reading.problem, None);
        assert!(!t.died());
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
        t.send(Job::Open(0, vec![0.0; 1000])).unwrap();
        wait_for_reads(&seen, 1);
        // "Hear me" ends while the guess is still held: a final reading queued behind it would
        // wait out the grace and take the engine for dead.
        let reading = t.finish(&mut Phrases::default());
        assert_eq!(reading, Reading::default());
        assert!(!t.died());
        // The guess finishes after its yap ended: it is not shown in the next one.
        release.send(()).unwrap();
        let (reply, answer) = channel();
        t.send(Job::Final(Vec::new(), reply)).unwrap();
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
        t.send(Job::Open(0, vec![0.0; guess])).unwrap();
        wait_for_reads(&seen, 1);
        std::thread::spawn(move || {
            std::thread::sleep(HELD_FOR);
            let _ = release.send(());
        });
        let reading = t.finish(&mut short_speech());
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
            let reading = t.finish(&mut phrases);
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
        t.send(Job::Open(0, vec![0.0; 1000])).unwrap();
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
        t.send(Job::Final(vec![vec![0.0; 100], vec![0.0; 200]], reply))
            .unwrap();
        let read = answer.recv_timeout(CEILING).unwrap();
        assert!(read[0].is_err());
        assert_eq!(read[1].as_deref().unwrap(), "200");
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
