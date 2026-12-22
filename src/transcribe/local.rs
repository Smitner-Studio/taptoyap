//! The local engines: Parakeet (CPU) and Whisper (GPU through Vulkan, Metal on macOS), both through transcribe.cpp.
//!
//! Neither model streams, and neither is given anything but audio: the `phrase` module has already
//! cut it at pauses, and the transcriber decides what is read when. The studio words go to
//! Whisper as its prompt.

use super::{Engine, Said, Word, checksum};
use crate::capture::SAMPLE_RATE;
use crate::config::{Config, EngineKind};
use crate::{Error, Result, words};
use std::path::PathBuf;
use transcribe_cpp::{
    Backend, Model, ModelOptions, RunExtension, RunOptions, Session, Transcript, WhisperRunOptions,
};

/// Where the packaged models live (set by the Nix package); `{dir}/parakeet.gguf`, `whisper.gguf`.
const MODEL_DIR_VAR: &str = "TAPTOYAP_MODEL_DIR";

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
}

fn model_path(cfg: &Config, file: &str) -> Result<PathBuf> {
    if let Some(p) = &cfg.engine.model {
        return Ok(PathBuf::from(p));
    }
    let dir = std::env::var_os(MODEL_DIR_VAR).ok_or_else(|| {
        Error::new(format!(
            "engine: no model: {MODEL_DIR_VAR} is unset (the package sets it) and engine.model is not in the config"
        ))
    })?;
    Ok(PathBuf::from(dir).join(file))
}

pub fn build(cfg: &Config) -> Result<LocalEngine> {
    let (name, file, backend) = match cfg.engine.name {
        EngineKind::Parakeet => ("parakeet", "parakeet.gguf", Backend::Cpu),
        EngineKind::Whisper => ("whisper", "whisper.gguf", GPU),
        _ => unreachable!("transcribe::build sends only local kinds here"),
    };
    let path = model_path(cfg, file)?;
    Ok(LocalEngine {
        name,
        session: Some(load(&path, cfg.engine.model_sha256.as_deref(), backend)?),
        path,
        own: cfg.engine.model_sha256.clone(),
        backend,
        run: run_options(name == "whisper", &cfg.words),
    })
}

/// Check the model (`own`: see `checksum`) and load it on `backend`; a GPU that will not load falls
/// back to the CPU, said on stderr.
fn load(path: &std::path::Path, own: Option<&str>, backend: Backend) -> Result<Session> {
    checksum::check(path, own)?;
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
/// defaults) and to expect the studio words. Parakeet takes no such extension.
fn run_options(whisper: bool, words: &[words::Word]) -> RunOptions {
    let family = whisper.then(|| {
        RunExtension::Whisper(WhisperRunOptions {
            no_speech_thold: Some(0.4),
            logprob_thold: Some(-0.7),
            initial_prompt: words::prompt(words),
            ..Default::default()
        })
    });
    RunOptions {
        family,
        ..Default::default()
    }
}

impl Engine for LocalEngine {
    fn name(&self) -> &str {
        self.name
    }

    fn read(&mut self, audio: &[f32]) -> Result<String> {
        self.hear(audio).map(|said| said.text)
    }

    fn hear(&mut self, audio: &[f32]) -> Result<Said> {
        let t = read_or_reload(
            &mut self.session,
            || load(&self.path, self.own.as_deref(), self.backend),
            |session| session.run(audio, &self.run),
        )?;
        Ok(Said::with(t.text.trim().to_string(), words_of(&t)))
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
