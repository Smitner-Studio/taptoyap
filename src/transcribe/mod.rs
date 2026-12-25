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

use crate::config::{Config, EngineKind, Language};
use crate::{Error, Result, words};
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
    /// The second reading of a short yap, if there was one (`Transcriber::finish_short`).
    pub again: Option<Duration>,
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
        )?;
        self.again.map_or(Ok(()), |again| {
            write!(f, ", read again {} ms", again.as_millis())
        })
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
    let spec = spec(cfg, kind, model, signed);
    Ok(Box::new(taptoyap_ears::open(spec)?))
}

/// What a local engine is told of the config.
fn spec(cfg: &Config, kind: Kind, model: PathBuf, signed: bool) -> Spec {
    Spec {
        kind,
        model,
        checksum: Some(Checksum {
            own: cfg.engine.model_sha256.clone(),
            pinned_only: signed,
        }),
        words: told(cfg).to_vec(),
        language: language(kind, cfg.engine.language),
        leave_out_ums: cfg.engine.leave_out_ums,
        threads: 0,
    }
}

/// Cohere is told the language, so that an accent is not taken for another one; the others find it out.
fn language(kind: Kind, spoken: Language) -> Option<String> {
    let code = match spoken {
        Language::English => "en",
        Language::German => "de",
    };
    (kind == Kind::Cohere).then(|| code.into())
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
    let mut engine = old.engine.clone();
    if languages(new).is_empty() {
        engine.language = new.engine.language;
    }
    if !can_leave_out_ums(new) {
        engine.leave_out_ums = new.engine.leave_out_ums;
    }
    engine != new.engine
        || (new.engine.name == EngineKind::Endpoint && old.endpoint != new.endpoint)
        || terms(old) != terms(new)
}

/// The words that reach the engine in use, from the top of the list: a few in the prompt of Whisper or a server, many for Cohere,
/// but only while "Write names right" is on, for it writes a listed name where it hears one near.
pub fn told(cfg: &Config) -> &[words::Word] {
    let (list, most) = match cfg.engine.name {
        EngineKind::Cohere => (cfg.fixed(), words::LEANT_TERMS),
        EngineKind::Parakeet => return &[],
        EngineKind::Whisper | EngineKind::Endpoint | EngineKind::Stub => {
            (&cfg.words[..], words::PROMPT_TERMS)
        }
    };
    &list[..most.min(list.len())]
}

fn terms(cfg: &Config) -> Vec<&str> {
    told(cfg).iter().map(|w| w.term.as_str()).collect()
}

/// The name of the engine in use, if it is told none of the words list.
pub fn untold(cfg: &Config) -> Option<&'static str> {
    match cfg.engine.name {
        EngineKind::Cohere if !cfg.typing.fix_names => Some("Cohere"),
        EngineKind::Parakeet => Some("Parakeet"),
        EngineKind::Cohere | EngineKind::Whisper | EngineKind::Endpoint | EngineKind::Stub => None,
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

/// The languages to choose from, where the engine in use is told one.
pub fn languages(cfg: &Config) -> &'static [(&'static str, Language)] {
    match cfg.engine.name {
        EngineKind::Cohere => &[("English", Language::English), ("German", Language::German)],
        _ => &[],
    }
}

/// Whether the engine in use can leave out ums, where it is asked to.
pub fn can_leave_out_ums(cfg: &Config) -> bool {
    cfg.engine.name == EngineKind::Cohere
}

/// What the engine in use does not do, for the settings to say: nothing is lost without a word.
pub fn limits(cfg: &Config) -> Option<String> {
    if cfg.engine.name != EngineKind::Cohere {
        return None;
    }
    let one = "It takes all you say for this language; Whisper works yours out by itself.";
    let list = match cfg.words.len() {
        0 => return Some(one.to_string()),
        n if n > words::LEANT_TERMS => format!("the first {} of {n}", words::LEANT_TERMS),
        n => n.to_string(),
    };
    Some(format!(
        "{one} It is told your words list ({list}) only while \"Write names right\" is on."
    ))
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
        for (kind, english, german) in [
            (Kind::Whisper, None, None),
            (Kind::Cohere, Some("en"), Some("de")),
            (Kind::Parakeet, None, None),
        ] {
            for (spoken, code) in [(Language::default(), english), (Language::German, german)] {
                assert_eq!(language(kind, spoken).as_deref(), code, "{kind:?}");
            }
        }
    }

    #[test]
    fn the_engine_is_told_what_the_switch_for_ums_says_and_only_cohere_has_one() {
        let mut cfg = Config::default();
        for on in [false, true] {
            cfg.engine.leave_out_ums = on;
            let spec = spec(&cfg, Kind::Cohere, PathBuf::new(), false);
            assert_eq!(spec.leave_out_ums, on);
        }
        assert!(!can_leave_out_ums(&cfg));
        cfg.engine.name = EngineKind::Cohere;
        assert!(can_leave_out_ums(&cfg));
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
    fn cohere_says_when_it_is_told_the_words_list_and_how_much_of_it() {
        let mut cfg = Config::default();
        assert_eq!(limits(&cfg), None);
        cfg.engine.name = EngineKind::Cohere;
        assert!(!limits(&cfg).unwrap().contains("words list"), "it is empty");
        cfg.words = vec![words::Word::new("NixOS")];
        let said = limits(&cfg).unwrap();
        assert!(said.ends_with("words list (1) only while \"Write names right\" is on."));
        cfg.words = vec![words::Word::new("NixOS"); 501];
        let said = limits(&cfg).unwrap();
        assert!(said.contains("words list (the first 500 of 501) only"));
    }

    #[test]
    fn cohere_is_told_the_words_only_while_names_are_written_right_and_parakeet_never() {
        let list: Vec<_> = (0..600).map(|i| format!("w{i}")).collect();
        let mut cfg = Config {
            words: list.iter().map(|w| words::Word::new(w)).collect(),
            ..Config::default()
        };
        for (engine, off, on) in [
            (EngineKind::Whisper, 60, 60),
            (EngineKind::Endpoint, 60, 60),
            (EngineKind::Cohere, 0, 500),
            (EngineKind::Parakeet, 0, 0),
        ] {
            cfg.engine.name = engine;
            for (right, many) in [(false, off), (true, on)] {
                cfg.typing.fix_names = right;
                assert_eq!(terms(&cfg), list[..many], "{engine:?}");
                let spec = spec(&cfg, Kind::Cohere, PathBuf::new(), false);
                assert_eq!(spec.words, cfg.words[..many], "{engine:?}");
                assert_eq!(untold(&cfg).is_some(), many == 0, "{engine:?}");
            }
        }
    }
}
