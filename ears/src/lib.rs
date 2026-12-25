//! The ears of Tap to Yap: speech to words, for any app that has sound. `phrase` judges where somebody
//! speaks, an `Engine` reads the words there, `nonsense` and `steady` say what of them can be shown. The app brings
//! the microphone, the threads and the pop-up. Nothing here is global, starts a thread, writes a file or
//! opens a socket, and no word that was said is in a log or an error.

mod checksum;
mod error;
mod local;
pub mod nonsense;
pub mod phrase;
pub mod reading;
mod said;
pub mod steady;
pub mod words;

pub use checksum::Checksum;
pub use error::{Error, Result};
pub use local::{Kind, LocalEngine, Spec, open};
pub use said::{Look, Said, Word, is_unsure, looks, measure_refresh};

use std::ops::Range;
use std::time::Duration;

/// All sound here is mono f32 at this rate.
pub const SAMPLE_RATE: u32 = 16_000;

/// How long `samples` samples of sound last.
pub fn length(samples: usize) -> Duration {
    Duration::from_micros(samples as u64 * 1_000_000 / u64::from(SAMPLE_RATE))
}

/// How long a read may take, and `SLOWEST` times its sound on top, before the engine is taken for hung: a bound for
/// a hang, not for a slow read, for Whisper on a CPU can read slower than real time and must not be cut. The
/// grace is for a whole window: Whisper fills up every sound to 30 s, so its shortest guess costs a full read.
const GRACE: Duration = Duration::from_secs(30);
const SLOWEST: u32 = 3;
/// No read of a local engine gets longer than this, a full window's bound, however long the sound: an app's
/// waits can build on it. Only Cohere reads more in one piece, up to 35 s (`local.rs`).
pub const LONGEST_READ: Duration = GRACE.saturating_add(Duration::from_secs(30 * SLOWEST as u64));

/// What reads. A read blocks until it is done, on the thread of whoever asks.
pub trait Engine: Send {
    fn name(&self) -> &str;
    /// The sounds to read for the words of a yap, one after the other. `sound` is all of it (16 kHz mono f32),
    /// `speech` the spans of it in which the phrase judge heard speech, in order: at least one, for a model may
    /// write words where nobody speaks. As it stands here: the speech alone, in one piece.
    fn pieces(&self, sound: &[f32], speech: &[Range<usize>]) -> Vec<Vec<f32>> {
        let spans: Vec<_> = speech.iter().map(|span| &sound[span.clone()]).collect();
        vec![spans.concat()]
    }
    /// Other sounds to read, once `pieces` were not read or read as nonsense; none where they would be the same.
    fn other_pieces(&self, _sound: &[f32], _speech: &[Range<usize>]) -> Option<Vec<Vec<f32>>> {
        None
    }
    /// Whether it reads the finished parts of a yap (`Phrases::parts`), pauses and all, while that goes on. `pieces` is
    /// then asked for what is left at the end.
    fn in_parts(&self) -> bool {
        false
    }
    /// The words in one piece.
    fn read(&mut self, piece: &[f32]) -> Result<String>;
    /// The words in one phrase, or in what there is of it, for the pop-up while the yap runs. An engine
    /// that is asked only when the yap is over hears none.
    fn hear(&mut self, _phrase: &[f32]) -> Result<Said> {
        Ok(Said::default())
    }
    /// Like `hear`, but if the model was stopped, because it wrote in a loop or without an end, the words it wrote
    /// until then come beside the error.
    fn hear_until_stopped(&mut self, phrase: &[f32]) -> Result<(Said, Option<Error>)> {
        self.hear(phrase).map(|said| (said, None))
    }
    /// The yap is over and its words are told: nothing of it stays in the engine.
    fn forget(&mut self) {}
    /// How long reading one piece of `sound` may take before the engine is taken for hung.
    fn patience(&self, sound: Duration) -> Duration {
        LONGEST_READ.min(GRACE + SLOWEST * sound)
    }
    /// The encoder's and the decoder's time in the last read, where the model tells.
    fn spent(&self) -> (Duration, Duration) {
        Default::default()
    }
}
