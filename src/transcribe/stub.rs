//! The stub engine: one canned word per 200 ms of speech, so the loop runs end to end without a
//! model and a longer reading is told apart from a shorter one. More words than people say in that
//! time would be nonsense to the worker.

use super::{Engine, Said};
use crate::Result;
use crate::capture::SAMPLE_RATE;

pub struct StubEngine;

fn words(samples: usize) -> String {
    let words = (1..=samples / (SAMPLE_RATE as usize / 5)).map(|i| format!("word{i}"));
    words.collect::<Vec<_>>().join(" ")
}

impl Engine for StubEngine {
    fn name(&self) -> &str {
        "stub"
    }

    fn read(&mut self, piece: &[f32]) -> Result<String> {
        Ok(words(piece.len()))
    }

    fn hear(&mut self, phrase: &[f32]) -> Result<Said> {
        Ok(Said::plain(words(phrase.len())))
    }
}
