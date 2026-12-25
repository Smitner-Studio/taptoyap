//! Speech to words, by one path: every `Engine` is given a yap's whole sound and the spans of it that are
//! speech (the `phrase` module finds them), says which pieces of it to read, and reads them. What a model
//! needs beyond that is in its own file: the local ones (the `ears` crate: transcribe.cpp Whisper, Cohere and Parakeet) or a server
//! (`server.rs`). What the rest of the app must know of the engine in use, it asks here.
//!
//! One engine is built when the process starts (models are heavy) and lives on the worker thread
//! of a `Transcriber`, the only thing that calls it: the preview drives the pop-up, the final
//! reading is the text that is typed.

mod server;
mod stub;
mod worker;

pub use stub::StubEngine;
pub use taptoyap_ears::{Engine, LONGEST_READ, Look, Said, Word, is_unsure, looks};
pub use worker::Transcriber;

use crate::config::{Config, EngineKind};
use crate::{Error, Result};
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;
use taptoyap_ears::{Checksum, Kind, Spec};

/// Where the packaged models live (set by the Nix package; a Mac app that holds its own goes first): `{dir}/whisper.gguf`, `cohere.gguf`, `parakeet.gguf`.
const MODEL_DIR_VAR: &str = "TAPTOYAP_MODEL_DIR";

/// What the pop-up shows while the yap runs. `sure` is a finished phrase read on its own;
/// `tentative` is the current guess for the phrase still being spoken. Neither is typed: the
/// final reading of the whole yap replaces both.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Words {
    pub sure: Vec<Word>,
    pub tentative: Vec<Word>,
}

/// The yap's final text. `problem` is set when a part of the reading failed and its words are
/// the preview's instead.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reading {
    pub text: String,
    pub problem: Option<Error>,
    pub times: Times,
}

/// Where the time went between a yap's end and its text. It holds no words, so it can be logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Times {
    /// How much sound the final reading had.
    pub sound: Duration,
    /// From the yap's end to the start of its final reading: a read that was in the way.
    pub wait: Duration,
    pub read: Duration,
    /// The model's encoder and decoder within `read` (`Engine::spent`).
    pub encode: Duration,
    pub decode: Duration,
}

impl fmt::Display for Times {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "sound {:.2} s, wait {} ms, read {} ms (encode {}, decode {})",
            self.sound.as_secs_f32(),
            self.wait.as_millis(),
            self.read.as_millis(),
            self.encode.as_millis(),
            self.decode.as_millis()
        )
    }
}

/// The model on this computer that `engine` reads with; none for the others.
fn local(engine: EngineKind) -> Option<Kind> {
    match engine {
        EngineKind::Parakeet => Some(Kind::Parakeet),
        EngineKind::Whisper => Some(Kind::Whisper),
        EngineKind::Cohere => Some(Kind::Cohere),
        EngineKind::Endpoint | EngineKind::Stub => None,
    }
}

/// Build the engine the config names.
pub fn build(cfg: &Config) -> Result<Box<dyn Engine>> {
    build_in(cfg, crate::signed_as_app())
}

/// `signed`: in the Mac app, which loads pinned models alone, whatever the config says.
fn build_in(cfg: &Config, signed: bool) -> Result<Box<dyn Engine>> {
    let Some(kind) = local(cfg.engine.name) else {
        let other: Box<dyn Engine> = match cfg.engine.name {
            EngineKind::Endpoint => Box::new(server::ServerEngine::new(cfg)),
            _ => Box::new(StubEngine),
        };
        return Ok(other);
    };
    let model = model(cfg, model_dir(), cfg.engine.name).ok_or_else(|| {
        Error::new(format!(
            "engine: no model: {MODEL_DIR_VAR} is unset (the package sets it) and engine.model is not in the config"
        ))
    })?;
    Ok(Box::new(taptoyap_ears::open(Spec {
        kind,
        model,
        checksum: Some(Checksum {
            own: cfg.engine.model_sha256.clone(),
            pinned_only: signed,
        }),
        words: cfg.words.clone(),
        language: language(kind),
        threads: 0,
    })?))
}

/// Cohere is told the language, so that an accent is not taken for another one; the others find it out.
fn language(kind: Kind) -> Option<String> {
    (kind == Kind::Cohere).then(|| "en".into())
}

fn model_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    if let Some(dir) = crate::macos::models() {
        return Some(dir);
    }
    std::env::var_os(MODEL_DIR_VAR).map(PathBuf::from)
}

/// The model `engine` loads: the file the config names, whichever engine is chosen, else its own in `dir`.
fn model(cfg: &Config, dir: Option<PathBuf>, engine: EngineKind) -> Option<PathBuf> {
    let named = cfg.engine.model.as_ref().map(PathBuf::from);
    named.or_else(|| Some(dir?.join(format!("{}.gguf", local(engine)?.name()))))
}

/// Whether choosing `engine` would load its own model, and it is there.
fn packaged(cfg: &Config, dir: Option<PathBuf>, engine: EngineKind) -> bool {
    cfg.engine.model.is_none() && model(cfg, dir, engine).is_some_and(|file| file.is_file())
}

/// Whether the engine built for `old` is not the one `new` asks for: only what the engine reads counts.
pub fn changed(old: &Config, new: &Config) -> bool {
    old.engine != new.engine
        || (new.engine.name == EngineKind::Endpoint && old.endpoint != new.endpoint)
        || (untold(new).is_none() && old.words != new.words)
}

/// The name of the engine in use, if it is told none of the words list.
pub fn untold(cfg: &Config) -> Option<&'static str> {
    match cfg.engine.name {
        EngineKind::Cohere => Some("Cohere"),
        EngineKind::Parakeet => Some("Parakeet"),
        EngineKind::Whisper | EngineKind::Endpoint | EngineKind::Stub => None,
    }
}

/// The engines to choose from. The app does not start without the model it is told to use, so of the
/// local ones only those that are there, and the one in use whatever it is.
pub fn choices(cfg: &Config) -> Vec<(String, EngineKind)> {
    let now = cfg.engine.name;
    let mut engines: Vec<_> = [
        ("Whisper", EngineKind::Whisper),
        ("Cohere", EngineKind::Cohere),
        ("Parakeet", EngineKind::Parakeet),
    ]
    .into_iter()
    .filter(|&(_, kind)| kind == now || packaged(cfg, model_dir(), kind))
    .map(|(name, kind)| (format!("{name}, on this computer"), kind))
    .collect();
    match now {
        EngineKind::Endpoint => {
            let host = cfg.voice_goes_to().unwrap_or("a server");
            engines.push((format!("Voice goes to {host}"), now));
        }
        EngineKind::Stub => engines.push(("Canned test words".to_string(), now)),
        _ => {}
    }
    engines
}

/// What the engine in use does not do, for the settings to say: nothing is lost without a word.
pub fn limits(cfg: &Config) -> Option<String> {
    if cfg.engine.name != EngineKind::Cohere {
        return None;
    }
    let english = "Hears English only; Whisper knows other languages.";
    Some(match cfg.words.len() {
        0 => english.to_string(),
        n => format!("{english} It does not read your words list ({n}); Whisper does."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_is_packaged_only_with_its_file_and_no_file_named_in_the_config() {
        let dir = std::env::temp_dir().join(format!("taptoyap-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("whisper.gguf"), "").unwrap();
        let mut cfg = Config::default();
        let there = |cfg: &Config, engine| packaged(cfg, Some(dir.clone()), engine);
        assert!(there(&cfg, EngineKind::Whisper));
        assert!(!there(&cfg, EngineKind::Cohere) && !there(&cfg, EngineKind::Endpoint));
        cfg.engine.model = Some(dir.join("whisper.gguf").display().to_string());
        assert!(!there(&cfg, EngineKind::Cohere) && !there(&cfg, EngineKind::Whisper));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_cohere_is_told_the_language() {
        assert_eq!(language(Kind::Cohere).as_deref(), Some("en"));
        assert_eq!(language(Kind::Whisper), None);
        assert_eq!(language(Kind::Parakeet), None);
    }

    /// The engine asks before it loads: transcribe.cpp never sees the file.
    #[test]
    fn a_model_nobody_vouched_for_is_not_loaded() {
        let path = std::env::temp_dir().join(format!("taptoyap-unknown-{}", std::process::id()));
        std::fs::write(&path, "abc").unwrap();
        let mut cfg = Config::default();
        cfg.engine.model = Some(path.display().to_string());
        let refused = build(&cfg).err().unwrap().to_string();
        assert!(
            refused.contains("not a model this version knows"),
            "{refused}"
        );
        // The Mac app takes no word for it from the config either.
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        cfg.engine.model_sha256 = Some(sum.to_string());
        let refused = build_in(&cfg, true).err().unwrap().to_string();
        assert!(refused.contains("only the models it knows"), "{refused}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_read_gets_time_for_a_whole_window_and_never_more_than_the_longest() {
        let bound = |secs| StubEngine.patience(Duration::from_secs(secs));
        // 9 s a read on a rented machine without a graphics chip; a home machine may take three times that.
        assert!(bound(0) > 3 * Duration::from_secs(9));
        assert!(bound(5) > bound(0));
        for secs in [30, 60, 3600] {
            assert_eq!(bound(secs), LONGEST_READ, "{secs} s of sound");
        }
    }

    #[test]
    fn an_engine_that_ignores_the_words_list_says_so() {
        let mut cfg = Config::default();
        assert_eq!(limits(&cfg), None);
        cfg.engine.name = EngineKind::Cohere;
        assert!(!limits(&cfg).unwrap().contains("words list"), "it is empty");
        cfg.words = vec![crate::words::Word::new("NixOS")];
        assert!(limits(&cfg).unwrap().contains("words list (1)"));
    }
}
