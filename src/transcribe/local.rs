//! The local engines, all through transcribe.cpp: Whisper and Cohere (GPU through Vulkan, Metal on macOS) and
//! Parakeet (CPU).
//!
//! None of them streams, and none is given anything but audio: the `phrase` module has already
//! cut it at pauses, and the transcriber decides what is read when. The studio words go to
//! Whisper as its prompt.

use super::nonsense::is_nonsense;
use super::{Engine, Said, Word, checksum};
use crate::capture::SAMPLE_RATE;
use crate::config::{Config, EngineKind};
use crate::{Error, Result, words};
use std::path::PathBuf;
use std::time::Duration;
use transcribe_cpp::{
    Backend, Model, ModelOptions, RunExtension, RunOptions, Session, Transcript, WhisperRunOptions,
};

/// Where the packaged models live (set by the Nix package; a Mac app that holds its own goes first): `{dir}/whisper.gguf`, `cohere.gguf`, `parakeet.gguf`.
const MODEL_DIR_VAR: &str = "TAPTOYAP_MODEL_DIR";

const NONSENSE: &str = "it could not make out what was said";

/// The GPU backend `Cargo.toml` compiles in for this system.
const GPU: Backend = if cfg!(target_os = "macos") {
    Backend::Metal
} else {
    Backend::Vulkan
};

pub struct LocalEngine {
    name: &'static str,
    path: PathBuf,
    /// The checksum the person gave for a model of theirs: a reload checks the file again.
    own: Option<String>,
    backend: Backend,
    /// `None` after a model broke and would not load or read again: the next read loads it.
    session: Option<Session>,
    run: RunOptions,
    /// See `Engine::spent`.
    spent: (Duration, Duration),
}

fn model_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some(dir) = crate::macos::models() {
        return Some(dir);
    }
    std::env::var_os(MODEL_DIR_VAR).map(PathBuf::from)
}

fn model_path(cfg: &Config, file: &str) -> Result<PathBuf> {
    if let Some(p) = &cfg.engine.model {
        return Ok(PathBuf::from(p));
    }
    let dir = model_dir().ok_or_else(|| {
        Error::new(format!(
            "engine: no model: {MODEL_DIR_VAR} is unset (the package sets it) and engine.model is not in the config"
        ))
    })?;
    Ok(dir.join(file))
}

/// A local engine's name, its packaged model's file, and where it runs.
fn parts(engine: EngineKind) -> Option<(&'static str, &'static str, Backend)> {
    match engine {
        EngineKind::Parakeet => Some(("parakeet", "parakeet.gguf", Backend::Cpu)),
        EngineKind::Whisper => Some(("whisper", "whisper.gguf", GPU)),
        EngineKind::Cohere => Some(("cohere", "cohere.gguf", GPU)),
        EngineKind::Endpoint | EngineKind::Stub => None,
    }
}

/// Whether choosing `engine` would load its own model: the package has the file, and the config names
/// none, which would be loaded whichever engine is chosen.
pub fn packaged(cfg: &Config, engine: EngineKind) -> bool {
    cfg.engine.model.is_none() && model_dir().is_some_and(|dir| holds(&dir, engine))
}

fn holds(dir: &std::path::Path, engine: EngineKind) -> bool {
    parts(engine).is_some_and(|(_, file, _)| dir.join(file).is_file())
}

pub fn build(cfg: &Config) -> Result<LocalEngine> {
    let (name, file, backend) =
        parts(cfg.engine.name).expect("transcribe::build sends only local kinds here");
    let path = model_path(cfg, file)?;
    Ok(LocalEngine {
        name,
        session: Some(load(&path, cfg.engine.model_sha256.as_deref(), backend)?),
        path,
        own: cfg.engine.model_sha256.clone(),
        backend,
        run: run_options(cfg.engine.name, &cfg.words),
        spent: Default::default(),
    })
}

/// Check the model (`own`: see `checksum`) and load it on `backend`; a GPU that will not load falls
/// back to the CPU, said on stderr.
fn load(path: &std::path::Path, own: Option<&str>, backend: Backend) -> Result<Session> {
    checksum::check(path, own).map_err(|e| e.say("The speech model is missing or changed"))?;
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
    model
        .session()
        .map_err(|e| Error::new(format!("engine: {e}")))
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
/// defaults) and to expect the studio words, which neither of the others is told. Cohere is told the
/// language, so that an accent is not taken for another one.
fn run_options(engine: EngineKind, words: &[words::Word]) -> RunOptions {
    let family = (engine == EngineKind::Whisper).then(|| {
        RunExtension::Whisper(WhisperRunOptions {
            no_speech_thold: Some(0.4),
            logprob_thold: Some(-0.7),
            initial_prompt: words::prompt(words),
            // Unsure of a reading, it reads again and draws words at random; 0 draws anew each time.
            seed: Some(1),
            ..Default::default()
        })
    });
    RunOptions {
        language: (engine == EngineKind::Cohere).then(|| "en".into()),
        family,
        ..Default::default()
    }
}

/// Cohere has no guard of its own against a loop, which it can fall into where only a babble is heard:
/// such a reading is a failed one. Whisper reads again by itself.
fn sensible(engine: &str, said: Said, samples: usize) -> Result<Said> {
    if engine == "cohere" && is_nonsense(&said.text, samples) {
        return Err(Error::new(NONSENSE));
    }
    Ok(said)
}

impl Engine for LocalEngine {
    fn name(&self) -> &str {
        self.name
    }

    fn whole_sound(&self) -> bool {
        self.name == "cohere"
    }

    fn read(&mut self, audio: &[f32]) -> Result<String> {
        self.hear(audio).map(|said| said.text)
    }

    fn spent(&self) -> (Duration, Duration) {
        self.spent
    }

    fn hear(&mut self, audio: &[f32]) -> Result<Said> {
        self.spent = Default::default();
        let t = read_or_reload(
            &mut self.session,
            || load(&self.path, self.own.as_deref(), self.backend),
            |session| session.run(audio, &self.run),
        )?;
        let ms = |ms: f32| Duration::from_secs_f32(ms.max(0.0) / 1000.0);
        self.spent = (ms(t.timings.encode_ms), ms(t.timings.decode_ms));
        let said = Said::with(t.text.trim().to_string(), words_of(&t));
        sensible(self.name, said, audio.len())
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
    use std::cell::Cell;

    #[test]
    fn whisper_draws_the_same_words_for_the_same_yap() {
        let Some(RunExtension::Whisper(whisper)) = run_options(EngineKind::Whisper, &[]).family
        else {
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
    fn an_engine_is_packaged_only_with_its_file_and_no_file_named_in_the_config() {
        let dir = std::env::temp_dir().join(format!("taptoyap-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("whisper.gguf"), "").unwrap();
        assert!(holds(&dir, EngineKind::Whisper));
        assert!(!holds(&dir, EngineKind::Cohere) && !holds(&dir, EngineKind::Endpoint));
        std::fs::remove_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.engine.model = Some("/models/whisper.gguf".into());
        assert!(!packaged(&cfg, EngineKind::Cohere) && !packaged(&cfg, EngineKind::Whisper));
    }

    #[test]
    fn only_whisper_is_told_the_words_and_only_cohere_the_language() {
        for (engine, words, language) in [
            (EngineKind::Whisper, true, None),
            (EngineKind::Cohere, false, Some("en")),
            (EngineKind::Parakeet, false, None),
        ] {
            let run = run_options(engine, &[]);
            assert_eq!(run.family.is_some(), words, "{engine:?}");
            assert_eq!(run.language.as_deref(), language, "{engine:?}");
        }
    }

    #[test]
    fn a_loop_of_coheres_is_a_failed_reading() {
        let read = |engine, text: &str| sensible(engine, Said::plain(text.into()), 8 * 16_000);
        let stuck = "I don't have a computer. ".repeat(40);
        assert!(read("cohere", &stuck).is_err());
        assert!(read("cohere", "I don't have a computer.").is_ok());
        assert!(read("whisper", &stuck).is_ok());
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
