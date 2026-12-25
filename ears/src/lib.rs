//! The ears of Tap to Yap: speech to words, for any app that has sound. `phrase` judges where somebody
//! speaks, an `Engine` reads the words there, `nonsense` and `steady` say what of them can be shown, and `words` holds
//! the names a person listed and writes them right (`words::Spelling`). The app brings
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
/// Stops a guess (`Engine::hear_until`) from another thread.
pub use transcribe_cpp::CancelToken;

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
    /// What is spoken in the sounds that come, as a code such as "en"; `None` leaves it to the model. Nothing is loaded anew.
    fn hear_as(&mut self, _language: Option<&str>) {}
    /// The words to expect in the sounds that come, and whether to leave out ums; the language stays. Nothing is
    /// loaded anew.
    fn expect(&mut self, _words: &[words::Word], _leave_out_ums: bool) {}
    /// The text of one piece.
    fn read(&mut self, piece: &[f32]) -> Result<String>;
    /// Like `read`, but if the model was stopped, because it wrote in a loop or without an end, the text it wrote
    /// until then comes beside the error.
    fn read_until_stopped(&mut self, piece: &[f32]) -> Result<(String, Option<Error>)> {
        self.read(piece).map(|text| (text, None))
    }
    /// The words in one phrase, or in what there is of it, and how each was said, for the pop-up while the yap runs.
    /// An engine that is asked only when the yap is over hears none.
    fn hear(&mut self, _phrase: &[f32]) -> Result<Said> {
        Ok(Said::default())
    }
    /// The yap is over and its words are told: nothing of it stays in the engine.
    fn forget(&mut self) {}
    /// Like `read`, for a guess that nobody wants any more once `over` is cancelled: the model is then stopped, where it can be. How a
    /// word was said it does not tell, for that takes longer.
    fn hear_until(&mut self, phrase: &[f32], _over: &CancelToken) -> Result<Said> {
        self.read(phrase).map(Said::plain)
    }
    /// How long reading one piece of `sound` may take before the engine is taken for hung.
    fn patience(&self, sound: Duration) -> Duration {
        LONGEST_READ.min(GRACE + SLOWEST * sound)
    }
    /// True for an engine that writes words for any bare second of sound, a cough too, and none for a cough once
    /// silence stands around it: its words for a short yap that a hand ended are worth typing only if it still writes
    /// some then.
    fn needs_silence(&self) -> bool {
        false
    }
    /// The text of that second reading, whose `sound` has the silence around it. It is there to tell whether anybody
    /// spoke, so nothing that was said is left out of it, whatever the person has left out of the text.
    fn read_amid_silence(&mut self, sound: &[f32]) -> Result<String> {
        self.read(sound)
    }
    /// The encoder's and the decoder's time in the last read, where the model tells.
    fn spent(&self) -> (Duration, Duration) {
        Default::default()
    }
}
