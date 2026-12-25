//! The local engines, all through transcribe.cpp: Whisper and Cohere (GPU through Vulkan, Metal on macOS) and
//! Parakeet (CPU).
//!
//! None of them streams, so a yap is read when it is over. Whisper and Parakeet are given its speech alone,
//! in windows; Cohere is given the whole of it. The studio words go to Whisper as its prompt, and Cohere leans towards them.

use crate::checksum::{self, Checksum};
use crate::{Engine, Error, Result, SAMPLE_RATE, Said, Word, words};
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;
use transcribe_cpp::{
    Backend, Model, ModelOptions, RunExtension, RunOptions, Session, SessionOptions, TimestampKind,
    Transcript, TranscriptStyle, WhisperRunOptions,
};

/// Whisper's own window: it takes as long over any shorter piece, so short phrases are read together.
const WINDOW: usize = SAMPLE_RATE as usize * 30;

/// The library cuts a sound longer than this itself, in its quietest place and with no eye for words. A piece without
/// speech can come of it, and for one Cohere writes words nobody said.
const UNCUT: usize = crate::phrase::PART_MOST;

/// The backend the app chose by a feature of this crate.
const GPU: Backend = if cfg!(feature = "metal") {
    Backend::Metal
} else if cfg!(feature = "vulkan") {
    Backend::Vulkan
} else {
    Backend::Cpu
};

/// The models this crate can read with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Parakeet,
    Whisper,
    Cohere,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Parakeet => "parakeet",
            Kind::Whisper => "whisper",
            Kind::Cohere => "cohere",
        }
    }
}

/// What a local engine is opened from: all it knows of the app it is used in.
pub struct Spec {
    pub kind: Kind,
    pub model: PathBuf,
    /// Checked each time the model is loaded; `None` is for an app that has checked the file itself.
    pub checksum: Option<Checksum>,
    /// The words to expect, for an engine that is told them.
    pub words: Vec<words::Word>,
    /// The language that is spoken, until `Engine::hear_as` says another.
    pub language: Option<String>,
    /// Without "um", and with few words said twice by accident: from Cohere, which alone can write so.
    pub leave_out_ums: bool,
    /// How many threads read on the processor; 0 leaves it to the library.
    pub threads: i32,
}

pub struct LocalEngine {
    /// Kept to load the model again, its checksum checked again, when it breaks.
    spec: Spec,
    backend: Backend,
    /// `None` after a model broke and would not load or read again: the next read loads it.
    session: Option<Session>,
    run: RunOptions,
    /// See `Engine::spent`.
    spent: (Duration, Duration),
}

pub fn open(spec: Spec) -> Result<LocalEngine> {
    let backend = match spec.kind {
        Kind::Parakeet => Backend::Cpu,
        Kind::Whisper | Kind::Cohere => GPU,
    };
    Ok(LocalEngine {
        session: Some(load(&spec, backend)?),
        backend,
        run: run_options(&spec),
        spec,
        spent: Default::default(),
    })
}

/// Check the model and load it on `backend`; a GPU that will not load falls back to the CPU, said on
/// stderr.
fn load(spec: &Spec, backend: Backend) -> Result<Session> {
    let path = &spec.model;
    if let Some(allowed) = &spec.checksum {
        checksum::check(path, allowed)
            .map_err(|e| e.say("The speech model is missing or changed"))?;
    }
    let open = |backend| {
        Model::load_with(
            path,
            &ModelOptions {
                backend,
                ..Default::default()
            },
        )
    };
    let model = match open(backend) {
        Ok(m) => m,
        Err(e) if backend != Backend::Cpu => {
            eprintln!("taptoyap: the GPU would not load the model ({e}); using the CPU");
            open(Backend::Cpu).map_err(|e| Error::new(format!("engine: {e}")))?
        }
        Err(e) => return Err(Error::new(format!("engine: {}: {e}", path.display()))),
    };
    session(&model, spec).map_err(|e| Error::new(format!("engine: {e}")))
}

fn session(model: &Model, spec: &Spec) -> std::result::Result<Session, transcribe_cpp::Error> {
    model.session_with(&SessionOptions {
        n_threads: spec.threads,
        ..Default::default()
    })
}

/// Read with the loaded model. One that broke is loaded again and reads the same audio once more, so
/// no words are lost: Metal fails every read after a graphics error, another program's included,
/// until its backend is made anew. A model that breaks again is an error, and is loaded by the next read.
fn read_or_reload<M, T>(
    loaded: &mut Option<M>,
    load: impl FnOnce() -> Result<M>,
    read: impl Fn(&mut M) -> std::result::Result<T, transcribe_cpp::Error>,
) -> Result<T> {
    use transcribe_cpp::Error::{Backend, OutOfMemory};
    let fail = |e: transcribe_cpp::Error| Error::new(e.to_string());
    if let Some(model) = loaded {
        match read(model) {
            Err(e @ (Backend(_) | OutOfMemory(_))) => {
                eprintln!("taptoyap: the speech model broke ({e}); loading it again");
            }
            done => return done.map_err(fail),
        }
    }
    // Freed before the next one loads: two do not fit every GPU.
    *loaded = None;
    let mut model = load()?;
    let text = read(&mut model).map_err(fail)?;
    *loaded = Some(model);
    Ok(text)
}

/// Whisper is told to drop a segment it thinks is not speech (stricter than its 0.6 and -1.0
/// defaults) and to expect the studio words. Cohere is given their terms to lean towards while it reads, which takes the
/// library patched as in `ears/transcribe-cpp`: as it comes, it warns and reads without them.
fn run_options(spec: &Spec) -> RunOptions {
    let family = (spec.kind == Kind::Whisper).then(|| {
        RunExtension::Whisper(WhisperRunOptions {
            no_speech_thold: Some(0.4),
            logprob_thold: Some(-0.7),
            initial_prompt: words::prompt(&spec.words),
            // Unsure of a reading, it reads again and draws words at random; 0 draws anew each time.
            seed: Some(1),
            ..Default::default()
        })
    });
    let vocabulary = match spec.kind {
        Kind::Cohere => words::leant(&spec.words),
        Kind::Whisper | Kind::Parakeet => Vec::new(),
    };
    RunOptions {
        language: spec.language.clone(),
        family,
        vocabulary,
        ..Default::default()
    }
}

/// How the person wants the text written.
fn style(spec: &Spec) -> TranscriptStyle {
    match spec.kind {
        Kind::Cohere if spec.leave_out_ums => TranscriptStyle::Clean,
        _ => TranscriptStyle::Default,
    }
}

/// The `speech` of `sound` in pieces of at most `max` samples, each cut in a pause and never inside a
/// phrase: one longer than `max` is a piece of its own.
fn windows(sound: &[f32], speech: &[Range<usize>], max: usize) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = Vec::new();
    for span in speech {
        let phrase = &sound[span.clone()];
        match out.last_mut() {
            Some(window) if window.len() + phrase.len() <= max => window.extend_from_slice(phrase),
            _ => out.push(phrase.to_vec()),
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

impl Engine for LocalEngine {
    fn name(&self) -> &str {
        self.spec.kind.name()
    }

    /// Whisper writes words such as "Thank you." for quiet it is made to read. Cohere mostly keeps silent
    /// there, and loses more words to the cutting (12.5 wrong in 100 on noisy clips, 29.2 with the pauses
    /// cut out) than it writes for the pauses.
    fn pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
        match self.spec.kind {
            Kind::Cohere => with_pauses(sound, speech),
            _ => windows(sound, speech, WINDOW),
        }
    }

    /// Where nobody speaks Cohere can fall into a loop.
    fn other_pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Option<Vec<Vec<f32>>> {
        (self.spec.kind == Kind::Cohere).then(|| windows(sound, speech, WINDOW))
    }

    /// The library asks between two steps of the decoder. The encoder, most of the time it takes, runs to its end.
    fn hear_until(&mut self, phrase: &[f32], over: &crate::CancelToken) -> Result<Said> {
        if let Some(session) = &mut self.session {
            session.set_cancel_token(over);
        }
        let said = self.read(phrase).map(Said::plain);
        if let Some(session) = &mut self.session {
            session.clear_cancel_token();
        }
        said
    }

    fn in_parts(&self) -> bool {
        self.spec.kind == Kind::Cohere
    }

    /// Whisper is told to drop what it takes for no speech (`run_options`).
    fn needs_silence(&self) -> bool {
        self.spec.kind == Kind::Cohere
    }

    /// Asked to leave out ums Cohere left out a lone "No", "Right" and "All right" here that it had just written.
    fn read_amid_silence(&mut self, sound: &[f32]) -> Result<String> {
        let (said, stopped) = self.said(sound, TimestampKind::None, TranscriptStyle::Default)?;
        stopped.map_or(Ok(said.text), Err)
    }

    fn hear_as(&mut self, language: Option<&str>) {
        self.run.language = language.map(str::to_string);
    }

    fn expect(&mut self, words: &[words::Word], leave_out_ums: bool) {
        self.spec.leave_out_ums = leave_out_ums;
        if self.spec.words != words {
            self.spec.words = words.to_vec();
            let language = self.run.language.take();
            self.run = run_options(&self.spec);
            self.run.language = language;
        }
    }

    fn read(&mut self, piece: &[f32]) -> Result<String> {
        let (text, stopped) = self.read_until_stopped(piece)?;
        stopped.map_or(Ok(text), Err)
    }

    /// Cohere's word times are work of their own, which changes no word: without them the text is there sooner. Whisper
    /// would be given another prompt then and write other words, and Parakeet has its times for nothing.
    fn read_until_stopped(&mut self, piece: &[f32]) -> Result<(String, Option<Error>)> {
        let times = match self.spec.kind {
            Kind::Cohere => TimestampKind::None,
            Kind::Whisper | Kind::Parakeet => TimestampKind::Auto,
        };
        let (said, stopped) = self.said(piece, times, style(&self.spec))?;
        Ok((said.text, stopped))
    }

    fn spent(&self) -> (Duration, Duration) {
        self.spent
    }

    fn hear(&mut self, phrase: &[f32]) -> Result<Said> {
        let (said, stopped) = self.said(phrase, TimestampKind::Auto, style(&self.spec))?;
        stopped.map_or(Ok(said), Err)
    }

    /// The library's session holds the last sound and its words until it is used again. A new one is empty, and
    /// the model stays loaded.
    fn forget(&mut self) {
        if let Some(used) = self.session.take() {
            let model = used.model();
            drop(used);
            // Without a new one the next read loads the model again.
            self.session = session(&model, &self.spec).ok();
        }
    }
}

impl LocalEngine {
    /// The words in `sound`. If the model was stopped, those it wrote until then come beside the error.
    fn said(
        &mut self,
        sound: &[f32],
        times: TimestampKind,
        style: TranscriptStyle,
    ) -> Result<(Said, Option<Error>)> {
        self.run.timestamps = times;
        self.run.transcript_style = style;
        self.spent = Default::default();
        let (t, stopped) = read_or_reload(
            &mut self.session,
            || load(&self.spec, self.backend),
            |session| match session.run(sound, &self.run) {
                Ok(t) => Ok((t, None)),
                Err(e) => match e.partial().cloned() {
                    Some(t) => Ok((t, Some(Error::new(e.to_string())))),
                    None => Err(e),
                },
            },
        )?;
        let ms = |ms: f32| Duration::from_secs_f32(ms.max(0.0) / 1000.0);
        self.spent = (ms(t.timings.encode_ms), ms(t.timings.decode_ms));
        let said = Said::with(t.text.trim().to_string(), words_of(&t));
        Ok((said, stopped))
    }
}

/// The words of `t` with what the model says of each: its token rows (a confidence apiece, the
/// least sure of a word's tokens counting) grouped by word, or, from a model that times words
/// only, the word rows. `Said::with` drops them all if they are not the words of the text.
fn words_of(t: &Transcript) -> Vec<Word> {
    let at = |ms: i64| ms.max(0) as usize * SAMPLE_RATE as usize / 1000;
    let mut out: Vec<Word> = Vec::new();
    if t.tokens.is_empty() {
        for w in &t.words {
            out.push(Word {
                text: w.text.trim().to_string(),
                span: Some(at(w.t0_ms)..at(w.t1_ms)),
                ..Default::default()
            });
        }
        return out;
    }
    let mut last = None;
    for tok in &t.tokens {
        if last != Some(tok.word_index) {
            out.push(Word::default());
            last = Some(tok.word_index);
        }
        let w = out.last_mut().expect("pushed above");
        w.text.push_str(&tok.text);
        if !tok.p.is_nan() {
            w.confidence = Some(w.confidence.map_or(tok.p, |c| c.min(tok.p)));
        }
        let span = at(tok.t0_ms)..at(tok.t1_ms);
        w.span = Some(match w.span.take() {
            Some(s) => s.start.min(span.start)..s.end.max(span.end),
            None => span,
        });
    }
    for w in &mut out {
        w.text = w.text.trim().to_string();
    }
    out.retain(|w| !w.text.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::phrase::Phrases;
    use std::cell::Cell;

    fn spec(kind: Kind) -> Spec {
        Spec {
            kind,
            model: PathBuf::new(),
            checksum: None,
            words: Vec::new(),
            language: None,
            leave_out_ums: false,
            threads: 0,
        }
    }

    /// Without a checksum the library itself is asked, so this also links all of it into the tests.
    #[test]
    fn a_model_that_is_not_there_is_an_error_without_a_checksum_too() {
        let opened = open(spec(Kind::Parakeet));
        assert!(opened.and_then(|mut e| e.read(&[0.0; 160])).is_err());
    }

    #[test]
    fn whisper_draws_the_same_words_for_the_same_yap() {
        let Some(RunExtension::Whisper(whisper)) = run_options(&spec(Kind::Whisper)).family else {
            panic!("Whisper has options of its own")
        };
        assert_eq!(whisper.seed, Some(1));
    }

    /// A model that breaks for good after `good` reads, as Metal's backend does.
    struct Breaks {
        good: usize,
    }

    fn read(m: &mut Breaks) -> std::result::Result<&'static str, transcribe_cpp::Error> {
        m.good = m
            .good
            .checked_sub(1)
            .ok_or_else(|| transcribe_cpp::Error::Backend("run: (status 8)".into()))?;
        Ok("words")
    }

    #[test]
    fn whisper_and_cohere_are_told_the_words_each_its_way_and_each_the_language_it_is_given() {
        for kind in [Kind::Whisper, Kind::Cohere, Kind::Parakeet] {
            for language in [None, Some("en"), Some("de")] {
                let mut spec = spec(kind);
                spec.language = language.map(str::to_string);
                assert!(run_options(&spec).vocabulary.is_empty(), "{kind:?}");
                spec.words = vec![words::Word::new("Glen"), words::Word::new("NixOS")];
                let run = run_options(&spec);
                let leant: &[&str] = match kind {
                    Kind::Cohere => &["Glen", "NixOS"],
                    _ => &[],
                };
                assert_eq!(run.vocabulary, leant, "{kind:?}");
                assert_eq!(run.family.is_some(), kind == Kind::Whisper, "{kind:?}");
                assert_eq!(run.language.as_deref(), language, "{kind:?}");
            }
        }
    }

    /// The length of each window of phrases of `lens`, a pause before each.
    fn sizes(lens: &[usize], max: usize) -> Vec<usize> {
        let (mut sound, mut speech) = (Vec::new(), Vec::new());
        for len in lens {
            sound.extend([0.0; 7]);
            speech.push(sound.len()..sound.len() + len);
            sound.extend(vec![1.0; *len]);
        }
        let windows = windows(&sound, &speech, max);
        assert!(
            windows.concat().iter().all(|s| *s == 1.0),
            "a pause is read"
        );
        windows.iter().map(Vec::len).collect()
    }

    #[test]
    fn a_long_yap_is_cut_between_phrases_never_inside_one_and_its_pauses_are_not_read() {
        assert_eq!(sizes(&[10, 10, 10], 30), [30], "a short one is one reading");
        assert_eq!(sizes(&[10, 10, 10, 5, 20, 3], 25), [20, 15, 23]);
        assert_eq!(
            sizes(&[10, 40, 3], 25),
            [10, 40, 3],
            "longer than the limit"
        );
    }

    fn unloaded(kind: Kind) -> LocalEngine {
        LocalEngine {
            spec: spec(kind),
            backend: Backend::Cpu,
            session: None,
            run: RunOptions::default(),
            spent: Default::default(),
        }
    }

    /// There is no model to read with here; how it would have been asked stands in `run`.
    #[test]
    fn only_cohere_leaves_out_ums_if_asked_in_a_guess_too_but_never_amid_silence() {
        for kind in [Kind::Whisper, Kind::Cohere, Kind::Parakeet] {
            for asked in [false, true] {
                let mut engine = unloaded(kind);
                engine.spec.leave_out_ums = asked;
                let want = asked && kind == Kind::Cohere;
                let clean = |e: &LocalEngine| e.run.transcript_style == TranscriptStyle::Clean;
                assert!(engine.hear(&[0.0; 160]).is_err());
                assert_eq!(clean(&engine), want, "{kind:?}, a guess");
                assert!(engine.read_amid_silence(&[0.0; 160]).is_err());
                assert!(!clean(&engine), "{kind:?}, amid silence");
                assert!(engine.read(&[0.0; 160]).is_err());
                assert_eq!(clean(&engine), want, "{kind:?}, the last reading");
            }
        }
    }

    /// There is no model to read with here; what it would have been asked for stands in `run`.
    #[test]
    fn where_only_the_text_is_wanted_only_cohere_is_asked_for_no_word_times() {
        for (kind, text_alone) in [
            (Kind::Cohere, TimestampKind::None),
            (Kind::Whisper, TimestampKind::Auto),
            (Kind::Parakeet, TimestampKind::Auto),
        ] {
            let mut engine = unloaded(kind);
            assert!(engine.read(&[0.0; 160]).is_err());
            assert_eq!(engine.run.timestamps, text_alone, "{kind:?}");
            assert!(engine.hear(&[0.0; 160]).is_err());
            assert_eq!(engine.run.timestamps, TimestampKind::Auto, "{kind:?}");
        }
    }

    #[test]
    fn a_language_told_later_goes_with_the_next_read() {
        let mut engine = unloaded(Kind::Cohere);
        for language in [Some("de"), None, Some("en")] {
            engine.hear_as(language);
            assert_eq!(engine.run.language.as_deref(), language);
        }
        engine.hear_as(Some("de"));
        engine.expect(&[words::Word::new("Glen")], true);
        assert_eq!(engine.run.language.as_deref(), Some("de"));
        assert_eq!(engine.run.vocabulary, ["Glen"]);
    }

    #[test]
    fn only_cohere_reads_the_pauses_too_and_only_it_has_windows_to_fall_back_on() {
        let secs = |s: usize| s * SAMPLE_RATE as usize;
        let sound = vec![0.0; secs(60)];
        let speech = [0..secs(14), secs(20)..secs(34), secs(40)..secs(54)];
        let lens = |pieces: Vec<Vec<f32>>| pieces.iter().map(Vec::len).collect::<Vec<_>>();
        let (uncut, cut) = (vec![secs(20); 3], vec![secs(28), secs(14)]);
        for (kind, first, others) in [
            (Kind::Cohere, uncut, Some(cut.clone())),
            (Kind::Whisper, cut.clone(), None),
            (Kind::Parakeet, cut.clone(), None),
        ] {
            let engine = unloaded(kind);
            assert_eq!(lens(engine.pieces(&sound, &speech)), first, "{kind:?}");
            assert_eq!(engine.in_parts(), others.is_some());
            assert_eq!(engine.other_pieces(&sound, &speech).map(lens), others);
        }
    }

    fn tone(ms: usize, amp: f32) -> Vec<f32> {
        (0..ms * 16).map(|i| amp * (i as f32 * 0.3).sin()).collect()
    }

    /// What Cohere is given of a yap, once it is seen that no piece is too long or without speech, and how many
    /// samples it is not given: none of a voice.
    fn given(parts: &[Vec<f32>]) -> (Vec<Vec<f32>>, usize) {
        let loud = |sound: &[f32]| sound.iter().filter(|s| s.abs() > 0.05).count();
        let sound = parts.concat();
        let mut phrases = Phrases::default();
        phrases.push(&sound, false);
        let pieces = unloaded(Kind::Cohere).pieces(&sound, &phrases.ended().speech);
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
    fn of_a_yap_read_in_parts_no_voice_is_left_out_and_every_piece_holds_speech() {
        let (room, voice) = (|ms| tone(ms, 0.001), |ms| tone(ms, 0.14));
        let loud = |sound: &[f32]| sound.iter().filter(|s| s.abs() > 0.05).count();
        // 33 s with short pauses alone, a longer pause, a word too short for a phrase, and quiet.
        let talk = [voice(3000), room(300)].concat().repeat(10);
        for (pause, end) in [(1000, 400), (1000, 3000), (3000, 0), (15_000, 8000)] {
            let sound = [&room(300), &talk, &room(pause), &voice(140), &room(end)];
            let sound = sound.map(|part| part.as_slice()).concat();
            let mut phrases = Phrases::default();
            phrases.push(&sound, false);
            let cut = phrases.parts().len();
            let spans = phrases.ended();
            let left = &sound[spans.rest..];
            let mut pieces = unloaded(Kind::Cohere).pieces(left, &spans.left());
            pieces.extend(spans.parts.iter().map(|p| sound[p.clone()].to_vec()));
            assert_eq!(cut, 1);
            assert_eq!(loud(&pieces.concat()), loud(&sound));
            // More than the short word.
            let least = 3000 * 16 / 2;
            assert!(pieces.iter().all(|p| p.len() <= UNCUT && loud(p) > least));
        }
    }

    #[test]
    fn a_model_that_broke_is_loaded_again_and_reads_the_same_audio() {
        let loads = Cell::new(0);
        let load = || {
            loads.set(loads.get() + 1);
            Ok(Breaks { good: 2 })
        };
        let mut model = Some(Breaks { good: 1 });
        for loaded in [0, 1, 1, 2] {
            assert_eq!(read_or_reload(&mut model, load, read).unwrap(), "words");
            assert_eq!(loads.get(), loaded);
        }
    }

    #[test]
    fn a_model_that_breaks_again_at_once_is_an_error_and_the_next_read_loads_it() {
        let mut model = Some(Breaks { good: 0 });
        let broken = || Ok(Breaks { good: 0 });
        assert!(read_or_reload(&mut model, broken, read).is_err());
        let gone = || Err(Error::new("the GPU is gone"));
        assert!(read_or_reload(&mut model, gone, read).is_err());
        let well = || Ok(Breaks { good: 1 });
        assert_eq!(read_or_reload(&mut model, well, read).unwrap(), "words");
    }

    #[test]
    fn a_read_refused_for_its_audio_loads_nothing() {
        let mut model = Some(());
        let refused = |(): &mut ()| Err::<(), _>(transcribe_cpp::Error::InputTooLong("x".into()));
        let load = || panic!("the model is well");
        assert!(read_or_reload(&mut model, load, refused).is_err());
        assert!(model.is_some());
    }
}
