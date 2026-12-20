//! The stub engine: one canned word per 100 ms of audio, so the loop runs end to end without a
//! model and a longer reading is told apart from a shorter one.

use super::Engine;
use crate::Result;
use crate::capture::SAMPLE_RATE;

pub struct StubEngine;

impl Engine for StubEngine {
    fn name(&self) -> &str {
        "stub"
    }

    fn read(&mut self, audio: &[f32]) -> Result<String> {
        let words = (1..=audio.len() / (SAMPLE_RATE as usize / 10)).map(|i| format!("word{i}"));
        Ok(words.collect::<Vec<_>>().join(" "))
    }
}
