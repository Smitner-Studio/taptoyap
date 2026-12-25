//! The capture seam: where audio comes from.
//!
//! The core calls `start` when a yap begins and drops the returned guard when it ends. Between
//! the two, the capture side pushes 16 kHz mono f32 chunks through the `AudioTx`. A capture sends
//! nothing until the device really captures, so the core's first chunk is the first real audio.
//!
//! Three captures: the microphone (`Microphone`: `pipewire.rs`, on macOS `macos/microphone.rs`), a
//! recorded clip (`WavCapture`, chosen by the `TAPTOYAP_WAV` variable, for tests and the live
//! check) and the stub.

#[cfg(target_os = "linux")]
mod pipewire;

#[cfg(target_os = "macos")]
pub use crate::macos::microphone::{Microphone, sources};
#[cfg(target_os = "linux")]
pub use pipewire::{Microphone, sources};

use crate::config::Config;
use crate::core::AudioTx;
use crate::{Error, Result};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
pub use taptoyap_ears::{SAMPLE_RATE, length};

/// One chunk is 20 ms: short enough that the first word is not held back, long enough that the
/// core is not flooded.
const CHUNK: usize = (SAMPLE_RATE / 50) as usize;

/// Dropping the guard stops capture.
pub trait CaptureGuard: Send {}

pub trait Capture: Send {
    fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>>;
}

/// The capture the config and environment name: the clip in `TAPTOYAP_WAV` if set, else the
/// stub for the stub engine, else the microphone.
pub fn default_capture(cfg: &Config) -> Result<Box<dyn Capture>> {
    if let Some(path) = crate::debug_var("TAPTOYAP_WAV") {
        return Ok(Box::new(WavCapture::open(Path::new(&path))?));
    }
    if cfg.canned() {
        return Ok(Box::new(StubCapture::default()));
    }
    #[cfg(target_os = "linux")]
    pipewire::ask();
    Ok(Box::new(Microphone {
        source: cfg.audio.source.clone(),
    }))
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

impl CaptureGuard for StopOnDrop {}

fn f32_samples(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_ne_bytes(*b))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// A recorded clip standing in for the microphone.
// ---------------------------------------------------------------------------------------------

/// A WAV clip played as if spoken, at the speed of speech like a microphone, then silence until
/// the yap ends (so the quiet timeout can fire).
pub struct WavCapture {
    samples: Arc<Vec<f32>>,
}

impl WavCapture {
    pub fn open(path: &Path) -> Result<WavCapture> {
        let bytes = std::fs::read(path)
            .map_err(|e| Error::new(format!("TAPTOYAP_WAV {}: {e}", path.display())))?;
        let samples = parse_wav(&bytes)
            .map_err(|e| Error::new(format!("TAPTOYAP_WAV {}: {e}", path.display())))?;
        Ok(WavCapture {
            samples: Arc::new(samples),
        })
    }
}

impl Capture for WavCapture {
    fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let samples = self.samples.clone();
        std::thread::spawn(move || {
            let mut chunks = samples.chunks(CHUNK);
            while !flag.load(Ordering::Relaxed) {
                let chunk = match chunks.next() {
                    Some(c) => c.to_vec(),
                    None => vec![0.0; CHUNK],
                };
                if !tx.send(chunk) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Ok(Box::new(StopOnDrop(stop)))
    }
}

/// `pcm` as a 16-bit mono WAV file at `rate`: the one writer, for the server engine's upload and
/// the clicks.
pub fn wav(rate: u32, pcm: &[i16]) -> Vec<u8> {
    let data = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend(b"RIFF");
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes()); // mono
    b.extend(rate.to_le_bytes());
    b.extend((rate * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    b.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    b
}

/// 16 kHz mono WAV, 16-bit integer or 32-bit float, to f32. Anything else is refused with the
/// command that converts it.
pub fn parse_wav(b: &[u8]) -> std::result::Result<Vec<f32>, String> {
    const HOW: &str = "need 16 kHz mono (ffmpeg -i in -ar 16000 -ac 1 out.wav)";
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err(format!("not a WAV file; {HOW}"));
    }
    let le16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let le32 = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (mut fmt, mut pos) = (None, 12);
    while pos + 8 <= b.len() {
        let size = le32(pos + 4) as usize;
        let body = pos + 8;
        let end = (body + size).min(b.len());
        match &b[pos..pos + 4] {
            b"fmt " if end - body >= 16 => {
                fmt = Some((le16(body), le16(body + 2), le32(body + 4), le16(body + 14)));
            }
            b"data" => {
                let (tag, channels, rate, bits) = fmt.ok_or("data before fmt")?;
                if channels != 1 || rate != SAMPLE_RATE {
                    return Err(HOW.into());
                }
                let data = &b[body..end];
                return match (tag, bits) {
                    (1, 16) => Ok(data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
                        .collect()),
                    (3, 32) => Ok(f32_samples(data)),
                    _ => Err(HOW.into()),
                };
            }
            _ => {}
        }
        pos = body + size + (size & 1);
    }
    Err("no audio in the file".into())
}

// ---------------------------------------------------------------------------------------------
// The stub.
// ---------------------------------------------------------------------------------------------

/// A chunk of room noise, `loud_chunks` of a tone for speech, then room noise until stopped.
/// `pace` is the real time between chunks. The room first, since speech is what rises over it: a
/// stream that began loud would be its own floor.
pub struct StubCapture {
    pub chunk_ms: u32,
    pub pace: Duration,
    pub loud_chunks: usize,
}

impl Default for StubCapture {
    fn default() -> Self {
        StubCapture {
            chunk_ms: 100,
            pace: Duration::from_millis(100),
            loud_chunks: 30,
        }
    }
}

impl Capture for StubCapture {
    fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let n = (SAMPLE_RATE * self.chunk_ms / 1000) as usize;
        let (pace, loud) = (self.pace, self.loud_chunks);
        std::thread::spawn(move || {
            let mut sent = 0;
            while !flag.load(Ordering::Relaxed) {
                let amp = if (1..=loud).contains(&sent) {
                    0.14
                } else {
                    0.001
                };
                let chunk = (0..n).map(|i| amp * (i as f32 * 0.3).sin());
                if !tx.send(chunk.collect()) {
                    break;
                }
                sent += 1;
                std::thread::sleep(pace);
            }
        });
        Ok(Box::new(StopOnDrop(stop)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(tag: u16, bits: u16, rate: u32, channels: u16, data: &[u8]) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend((36 + data.len() as u32).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(tag.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * u32::from(bits / 8)).to_le_bytes());
        v.extend((bits / 8).to_le_bytes());
        v.extend(bits.to_le_bytes());
        v.extend(b"data");
        v.extend((data.len() as u32).to_le_bytes());
        v.extend(data);
        v
    }

    #[test]
    fn wav_16_bit_and_float_parse_and_others_say_how_to_convert() {
        let pcm = wav(1, 16, 16_000, 1, &[0, 0x40, 0, 0xc0]);
        assert_eq!(parse_wav(&pcm).unwrap(), vec![0.5, -0.5]);
        let float = wav(3, 32, 16_000, 1, &0.25f32.to_le_bytes());
        assert_eq!(parse_wav(&float).unwrap(), vec![0.25]);
        let stereo = wav(1, 16, 16_000, 2, &[0, 0, 0, 0]);
        assert!(parse_wav(&stereo).unwrap_err().contains("ffmpeg"));
        let fast = wav(1, 16, 44_100, 1, &[0, 0]);
        assert!(parse_wav(&fast).unwrap_err().contains("ffmpeg"));
        assert!(parse_wav(b"nonsense").is_err());
    }
}
