//! The three quiet clicks: listening started, done, problem.
//!
//! Synthesized here (a sine with a 1 ms rise and a fast fall, about -20 dBFS, 48 kHz mono
//! 16-bit), so nothing is bundled or fetched and there is no licence to carry. Written once at
//! start under `$XDG_RUNTIME_DIR` and played with `pw-play` (`afplay` on macOS), a process with no window, so a click
//! never takes focus. A click is a courtesy: a missing player or sink never fails a yap.
//!
//! The listening click plays on `Event::CaptureStarted`, when the microphone has really begun
//! (never on the trigger); done when the yap ends; problem on any `Event::Error`. The core tells
//! the phrase judge that `CLICK_GUARD` of audio after the first sound is not speech, so the listening
//! click is not heard as words or as the yap still going.

use crate::capture::wav;
use crate::control;
use crate::event::{Bus, Event, State};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const AMP: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    Listening,
    Done,
    Problem,
}

impl Cue {
    const ALL: [Cue; 3] = [Cue::Listening, Cue::Done, Cue::Problem];

    fn file(self) -> &'static str {
        match self {
            Cue::Listening => "listening.wav",
            Cue::Done => "done.wav",
            Cue::Problem => "problem.wav",
        }
    }

    /// One click: (start ms, Hz, fall time constant ms, gain). Rising pitch opens, one tick
    /// closes, and problem is low and slow, so the three read apart.
    fn ticks(self) -> &'static [(f64, f64, f64, f64)] {
        match self {
            Cue::Listening => &[(0.0, 1300.0, 9.0, 1.0), (70.0, 1950.0, 9.0, 1.0)],
            Cue::Done => &[(0.0, 1100.0, 12.0, 0.9)],
            Cue::Problem => &[(0.0, 330.0, 28.0, 1.4), (130.0, 250.0, 28.0, 1.4)],
        }
    }
}

/// The cue an event sounds, if any.
pub fn cue_for(event: &Event) -> Option<Cue> {
    match event {
        Event::CaptureStarted => Some(Cue::Listening),
        Event::State(State::Finishing) => Some(Cue::Done),
        Event::Error(_) => Some(Cue::Problem),
        _ => None,
    }
}

/// A cue as a complete WAV file.
pub fn synth(cue: Cue) -> Vec<u8> {
    let ticks = cue.ticks();
    let end_ms = ticks.iter().map(|t| t.0 + 8.0 * t.2).fold(0.0, f64::max);
    let n = (end_ms * f64::from(RATE) / 1000.0) as usize;
    let pcm: Vec<i16> = (0..n)
        .map(|i| {
            let ms = i as f64 * 1000.0 / f64::from(RATE);
            let v: f64 = ticks
                .iter()
                .filter(|t| ms >= t.0)
                .map(|&(at, hz, tau, gain)| {
                    let d = ms - at;
                    let rise = d.min(1.0);
                    gain * rise
                        * (-d / tau).exp()
                        * (2.0 * std::f64::consts::PI * hz * d / 1000.0).sin()
                })
                .sum();
            ((v * AMP).clamp(-1.0, 1.0) * 32767.0).round() as i16
        })
        .collect();
    wav(RATE, &pcm)
}

fn render(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for cue in Cue::ALL {
        std::fs::write(dir.join(cue.file()), synth(cue))?;
    }
    Ok(())
}

fn play(file: PathBuf) {
    std::thread::spawn(move || {
        let mut player = if cfg!(target_os = "macos") {
            Command::new("/usr/bin/afplay")
        } else {
            let mut player = Command::new("pw-play");
            player.arg("--media-role=Notification");
            player
        };
        let Ok(mut child) = player
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        // A player with no sink to drain into waits for ever: bound it.
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

/// The cue an event sounds while the clicks are on; `Event::Config` switches them (`sounds.clicks`).
fn cue_when(on: &mut bool, event: &Event) -> Option<Cue> {
    if let Event::Config(c) = event {
        *on = c.sounds.clicks;
    }
    cue_for(event).filter(|_| *on)
}

/// Play the clicks for the bus's events, on a thread of their own, while `sounds.clicks` is on
/// (`clicks` at start, then each `Event::Config`). Does nothing if the files cannot be written.
pub fn start(bus: &Bus, clicks: bool) {
    let Some(runtime) = control::runtime_dir() else {
        return;
    };
    let dir = PathBuf::from(runtime).join("taptoyap-clicks");
    if render(&dir).is_err() {
        return;
    }
    let events = bus.subscribe();
    std::thread::spawn(move || {
        let mut on = clicks;
        for event in events {
            if let Some(cue) = cue_when(&mut on, &event) {
                play(dir.join(cue.file()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::SAMPLE_RATE;
    use crate::core::CLICK_GUARD;
    use crate::phrase::Phrases;

    #[test]
    fn each_moment_has_its_click() {
        assert_eq!(cue_for(&Event::CaptureStarted), Some(Cue::Listening));
        assert_eq!(cue_for(&Event::State(State::Finishing)), Some(Cue::Done));
        assert_eq!(cue_for(&Event::Error("x".into())), Some(Cue::Problem));
        // A paste that did not land is told once as an error (the cue), once to the pop-up (no cue).
        let unpasted = crate::event::Paste::Unpasted(String::new());
        assert_eq!(cue_for(&Event::Paste(unpasted)), None);
        // Not the trigger: the state only becomes listening, and the click waits for sound.
        assert_eq!(cue_for(&Event::State(State::Listening)), None);
        assert_eq!(cue_for(&Event::State(State::Idle)), None);
        assert_eq!(cue_for(&Event::Level(0.5)), None);
    }

    #[test]
    fn a_reload_switches_the_clicks_on_and_off() {
        let config = |clicks| {
            let text = format!("[sounds]\nclicks = {clicks}");
            Event::Config(std::sync::Arc::new(
                crate::config::Config::from_toml(&text).unwrap(),
            ))
        };
        let mut on = false;
        assert_eq!(cue_when(&mut on, &Event::CaptureStarted), None);
        assert_eq!(cue_when(&mut on, &config(true)), None);
        assert_eq!(
            cue_when(&mut on, &Event::CaptureStarted),
            Some(Cue::Listening)
        );
        assert_eq!(cue_when(&mut on, &config(false)), None);
        assert_eq!(cue_when(&mut on, &Event::Error("x".into())), None);
    }

    #[test]
    fn a_click_is_a_short_quiet_wav() {
        for cue in Cue::ALL {
            let wav = synth(cue);
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..16], b"WAVEfmt ");
            let pcm: Vec<i16> = wav[44..]
                .chunks(2)
                .map(|c| i16::from_le_bytes([c[0], c[1]]))
                .collect();
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap();
            let ms = pcm.len() * 1000 / RATE as usize;
            assert!((50..400).contains(&ms), "{cue:?} lasts {ms} ms");
            assert!((1000..9000).contains(&peak), "{cue:?} peaks at {peak}");
        }
        // The listening click ends well inside the core's click guard.
        let ms = (synth(Cue::Listening).len() - 44) / 2 * 1000 / RATE as usize;
        assert!(Duration::from_millis(ms as u64) < CLICK_GUARD);
    }

    /// Samples of a microphone in a millisecond.
    const MS: usize = SAMPLE_RATE as usize / 1000;

    /// Room noise at about -60 dBFS.
    fn room(ms: usize) -> Vec<f32> {
        (0..ms * MS)
            .map(|i| 0.001 * (i as f32 * 1.7).sin())
            .collect()
    }

    /// A hum of about 200 Hz, a pitch that a voice has.
    fn hum(ms: usize, amp: f32) -> Vec<f32> {
        (0..ms * MS)
            .map(|i| amp * (i as f32 * 0.08).sin())
            .collect()
    }

    /// `sound` with our own listening click over it `at` ms after its beginning, as a microphone at 16 kHz hears it,
    /// `db` under the file that is played (48 kHz, 16 bits).
    fn with_click(mut sound: Vec<f32>, at: usize, db: f32) -> Vec<f32> {
        let file = synth(Cue::Listening);
        let click = file[44..].as_chunks::<6>().0.iter().map(|c| {
            let sample = |i| f32::from(i16::from_le_bytes([c[i], c[i + 1]]));
            (sample(0) + sample(2) + sample(4)) / 3.0 / 32768.0
        });
        for (x, c) in sound[at * MS..].iter_mut().zip(click) {
            *x += c * 10_f32.powf(db / 20.0);
        }
        sound
    }

    /// What the judge finds in the whole of a short yap that a hand ended. Pushed as deaf, or the judge that runs along
    /// would answer first.
    fn short_word(sound: &[f32]) -> bool {
        let mut phrases = Phrases::default();
        phrases.push(sound, true);
        assert!(!phrases.spoke());
        phrases.ended_by_hand();
        assert!(phrases.short());
        !phrases.short_speech(sound).is_empty()
    }

    /// The judge knows the click by its two tones (`phrase::is_click`): these are the ones it is made of.
    #[test]
    fn a_short_word_is_heard_through_our_own_click_and_the_click_alone_is_none() {
        for db in [0.0, -12.0, -24.0] {
            for at in (20..=150).step_by(10) {
                assert!(
                    !short_word(&with_click(room(1000), at, db)),
                    "{db} dB, {at} ms"
                );
                let word = [hum(300, 0.14), room(300)].concat();
                assert!(short_word(&with_click(word, at, db)), "{db} dB, {at} ms");
            }
        }
    }
}
