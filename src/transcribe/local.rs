//! The local engines: Parakeet (CPU) and Whisper (GPU through Vulkan), both through transcribe.cpp.
//!
//! Neither model streams, and neither is given anything but audio: the `phrase` module has already
//! cut it at pauses, and the transcriber decides what is read when. The studio words go to
//! Whisper as its prompt.

use super::{Engine, Said, Word};
use crate::capture::SAMPLE_RATE;
use crate::config::{Config, EngineKind};
use crate::{Error, Result, words};
use std::path::PathBuf;
use transcribe_cpp::{
    Backend, Model, ModelOptions, RunExtension, RunOptions, Session, Transcript, WhisperRunOptions,
};

/// Where the packaged models live (set by the Nix package); `{dir}/parakeet.gguf`, `whisper.gguf`.
const MODEL_DIR_VAR: &str = "TAPTOYAP_MODEL_DIR";

pub struct LocalEngine {
    name: &'static str,
    session: Session,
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
        EngineKind::Whisper => ("whisper", "whisper.gguf", Backend::Vulkan),
        _ => unreachable!("transcribe::build sends only local kinds here"),
    };
    Ok(LocalEngine {
        name,
        session: load(&model_path(cfg, file)?, backend)?,
        run: run_options(name == "whisper", &cfg.words),
    })
}

/// Load the model on `backend`; a GPU that will not load falls back to the CPU, said on stderr.
fn load(path: &std::path::Path, backend: Backend) -> Result<Session> {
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
        let t = self
            .session
            .run(audio, &self.run)
            .map_err(|e| Error::new(e.to_string()))?;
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
