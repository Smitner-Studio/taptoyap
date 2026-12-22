//! Speech to words. An `Engine` only reads audio: the audio it is handed is already one phrase or
//! a few (the `phrase` module finds them), and it answers with the words in it. Local engines now
//! (transcribe.cpp Parakeet and Whisper), or a server that reads the whole yap at the end.
//!
//! One engine is built when the process starts (models are heavy) and lives on the worker thread
//! of a `Transcriber`, the only thing that calls it: the preview drives the pop-up, the final
//! reading is the text that is typed.

mod checksum;
mod said;
mod server;
mod stub;
mod worker;

mod local;

pub use said::{Look, Said, Word, is_unsure, looks};
pub use stub::StubEngine;
pub use worker::Transcriber;

use crate::Result;
use crate::config::{Config, EngineKind};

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
    pub problem: Option<String>,
}

pub trait Engine: Send {
    fn name(&self) -> &str;
    /// The words in `audio` (16 kHz mono f32), however much of it: a phrase, or a window of many.
    fn read(&mut self, audio: &[f32]) -> Result<String>;
    /// `read`, with how each word was said where the model tells; the pop-up's preview uses it.
    fn hear(&mut self, audio: &[f32]) -> Result<Said> {
        self.read(audio).map(Said::plain)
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
        EngineKind::Parakeet | EngineKind::Whisper => Ok(Box::new(local::build(cfg)?)),
        EngineKind::Endpoint => Ok(Box::new(server::ServerEngine::new(cfg))),
    }
}
