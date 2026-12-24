//! Speech to words. An `Engine` only reads audio: the audio it is handed is already one phrase or
//! a few (the `phrase` module finds them), and it answers with the words in it. Local engines now
//! (transcribe.cpp Whisper, Cohere and Parakeet), or a server that reads the whole yap at the end.
//!
//! One engine is built when the process starts (models are heavy) and lives on the worker thread
//! of a `Transcriber`, the only thing that calls it: the preview drives the pop-up, the final
//! reading is the text that is typed.

mod checksum;
mod nonsense;
mod said;
mod server;
mod steady;
mod stub;
mod worker;

mod local;

pub use local::packaged;
pub use said::{Look, Said, Word, is_unsure, looks};
pub use stub::StubEngine;
pub use worker::{LONGEST_READ, Transcriber};

use crate::config::{Config, EngineKind};
use crate::{Error, Result};
use std::fmt;
use std::time::Duration;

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

pub trait Engine: Send {
    fn name(&self) -> &str;
    /// The words in `audio` (16 kHz mono f32), however much of it: a phrase, or a window of many.
    fn read(&mut self, audio: &[f32]) -> Result<String>;
    /// `read`, with how each word was said where the model tells; the pop-up's preview uses it.
    fn hear(&mut self, audio: &[f32]) -> Result<Said> {
        self.read(audio).map(Said::plain)
    }
    /// True for an engine that is given the yap's whole sound at the end, in pieces that each hold speech, once the phrase judge has heard
    /// speech in it: one that mostly keeps silent where nobody speaks loses more words to the
    /// judge's cutting than it writes for the pauses.
    fn whole_sound(&self) -> bool {
        false
    }
    /// The encoder's and the decoder's time in the last read, where the model tells.
    fn spent(&self) -> (Duration, Duration) {
        Default::default()
    }
    /// True for an engine that is not asked for a preview and reads the yap in one piece (a
    /// server: a request per phrase would be slow and far).
    fn whole_yap(&self) -> bool {
        false
    }
}

/// Build the engine the config names.
pub fn build(cfg: &Config) -> Result<Box<dyn Engine>> {
    match cfg.engine.name {
        EngineKind::Stub => Ok(Box::new(StubEngine)),
        EngineKind::Parakeet | EngineKind::Whisper | EngineKind::Cohere => {
            Ok(Box::new(local::build(cfg)?))
        }
        EngineKind::Endpoint => Ok(Box::new(server::ServerEngine::new(cfg))),
    }
}
