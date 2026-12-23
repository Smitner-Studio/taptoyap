//! The Full pop-up's lemon: dark while it sleeps, it wakes when it hears a sound over the room's own, moves
//! with it (`feel.rs`) and looks at the pointer. `lemon.rs` draws it; this file keeps the picture. The head
//! follows the pointer on a critically damped spring.

use super::feel;
use super::lemon::{self, Face};
use gpui::RenderImage;
use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

pub const WIDTH: f32 = 372.0;
pub const HEIGHT: f32 = 68.0;
/// The lemon's cell in the card.
pub const CELL: (f32, f32) = (72.0, 68.0);
/// The head turns all the way when the pointer is `REACH` pixels to the side of the
/// pop-up's centre, and not at all inside `DEAD_ZONE`, with no jump at its edge.
const DEAD_ZONE: f32 = 60.0;
const REACH: f32 = 600.0;
/// Up and down: the pop-up sits at the foot of the screen, so the way up is long (the head looks
/// all the way up at `REACH_UP` pixels above its centre) and the way down is the strip beneath it.
const DEAD_Y: f32 = 30.0;
const REACH_UP: f32 = 500.0;
const REACH_DOWN: f32 = 70.0;
/// All the way, in radians: to the side, and up or down.
const TURN: (f32, f32) = (0.52, 0.30);
/// The head's spring: natural frequency in radians per second. Critically damped, so it never
/// overshoots; it covers 95% of the way in about a third of a second.
const SPRING: f32 = 9.0;
/// Closer than this to the target the spring is at rest.
const SETTLED: f32 = 0.002;
/// Two faces closer than this in every part look the same: no new picture.
const SAME: f32 = 0.004;

pub struct Stage {
    /// Shocked: the words went nowhere.
    pub shocked: bool,
    /// What the voice makes of the face, to the front.
    face: Face,
    /// Where the pointer aims the head, each axis -1.0 to 1.0 (yaw: left to right; pitch: up to
    /// down), where the head is now and how fast it is moving.
    aim: (f32, f32),
    head: (f32, f32),
    speed: (f32, f32),
    /// Pixels to a point on the screen the card is on, as its last drawing found it.
    scale: Cell<f32>,
    /// The picture on show, the face and the scale it was drawn for, and the ones it replaced, which the
    /// window still holds.
    shown: Option<(Arc<RenderImage>, Face, f32)>,
    old: Vec<Arc<RenderImage>>,
    drawn: Option<Instant>,
}

impl Stage {
    pub fn new() -> Stage {
        Stage {
            shocked: false,
            face: Face::default(),
            aim: (0.0, 0.0),
            head: (0.0, 0.0),
            speed: (0.0, 0.0),
            scale: Cell::new(2.0),
            shown: None,
            old: Vec::new(),
            drawn: None,
        }
    }

    /// Aim the head: yaw -1.0 at the left to 1.0 at the right, pitch -1.0 up to 1.0 down.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.aim = (yaw.clamp(-1.0, 1.0), pitch.clamp(-1.0, 1.0));
    }

    /// A new yap: asleep at once, before the window shows.
    pub fn reset(&mut self) {
        let (shown, old, scale) = (
            self.shown.take(),
            std::mem::take(&mut self.old),
            self.scale.get(),
        );
        *self = Stage {
            shown,
            old,
            scale: Cell::new(scale),
            ..Stage::new()
        };
        self.draw();
    }

    /// Move the head on by `dt` seconds, and take the `face` the voice makes. True when there is a new
    /// picture: a lemon at rest asks for none.
    pub fn step(&mut self, now: Instant, dt: f32, face: Face) -> bool {
        self.face = face;
        for (x, v, to) in [
            (&mut self.head.0, &mut self.speed.0, self.aim.0),
            (&mut self.head.1, &mut self.speed.1, self.aim.1),
        ] {
            feel::spring(x, v, to, SPRING, SETTLED, dt);
        }
        if self
            .drawn
            .is_some_and(|at| now.duration_since(at) < feel::PICTURE)
        {
            return false;
        }
        let new = self.draw();
        if new {
            self.drawn = Some(now);
        }
        new
    }

    /// The picture on show is not the one it should be: the next step draws it.
    pub fn behind(&self) -> bool {
        let shown = self.shown.as_ref();
        shown.is_none_or(|(_, shown, _)| !same(shown, &self.face()))
    }

    /// How it looks now.
    fn face(&self) -> Face {
        if self.shocked {
            return Face {
                tilt: 0.15,
                oh: 1.0,
                eyes: 1.0,
                wide: 1.0,
                lit: 1.0,
                ..Face::default()
            };
        }
        Face {
            yaw: self.head.0 * TURN.0,
            pitch: self.head.1 * TURN.1,
            ..self.face
        }
    }

    /// Draw the face, if it looks different from the one on show. True when it did.
    pub fn draw(&mut self) -> bool {
        let (face, scale) = (self.face(), self.scale.get());
        if let Some((_, shown, at)) = &self.shown
            && *at == scale
            && same(shown, &face)
        {
            return false;
        }
        let side = |points: f32| (points * scale).round() as usize;
        let (w, h) = (side(CELL.0), side(CELL.1));
        let mut pixels = lemon::render(w, h, face);
        // GPUI holds pictures as BGRA.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let buffer = image::RgbaImage::from_raw(w as u32, h as u32, pixels).expect("w by h pixels");
        let picture = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some((old, ..)) = self.shown.replace((picture, face, scale)) {
            self.old.push(old);
        }
        true
    }

    /// The picture to show on a screen with `scale` pixels to a point; one of another scale is drawn
    /// anew at the next step.
    pub fn picture(&self, scale: f32) -> Option<Arc<RenderImage>> {
        self.scale.set(scale);
        self.shown.as_ref().map(|(picture, ..)| picture.clone())
    }

    /// The pictures that are on show no more, for the window to let go: it keeps each it has drawn.
    pub fn stale(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.old)
    }
}

fn same(a: &Face, b: &Face) -> bool {
    [
        a.yaw - b.yaw,
        a.pitch - b.pitch,
        a.tilt - b.tilt,
        a.open - b.open,
        a.oh - b.oh,
        a.eyes - b.eyes,
        a.wide - b.wide,
        a.lit - b.lit,
        a.squash - b.squash,
    ]
    .iter()
    .all(|d| d.abs() < SAME)
}

/// How far the head turns toward a pointer `dx` pixels right of the pop-up's centre (negative:
/// left): nothing inside the dead zone, then rising to a full turn at `REACH`.
pub fn facing(dx: f32) -> f32 {
    let beyond = (dx.abs() - DEAD_ZONE).max(0.0) / (REACH - DEAD_ZONE);
    dx.signum() * beyond.min(1.0)
}

/// The same up and down, for a pointer `dy` pixels below the pop-up's centre (negative: above):
/// -1.0 is all the way up, 1.0 all the way down.
pub fn facing_y(dy: f32) -> f32 {
    if dy < 0.0 {
        -((-dy - DEAD_Y).max(0.0) / (REACH_UP - DEAD_Y)).min(1.0)
    } else {
        (dy / REACH_DOWN).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{Capture, CaptureGuard};
    use crate::config::Config;
    use crate::core::{AudioTx, Parts};
    use crate::event::{Bus, Event, State};
    use crate::ui::card::Card;
    use crate::ui::popup::FRAME;
    use std::time::Duration;

    const DT: f32 = 0.033;
    const TALKS: Face = Face {
        yaw: 0.0,
        pitch: 0.0,
        tilt: 0.0,
        open: 1.0,
        oh: 0.0,
        eyes: 0.0,
        wide: 0.0,
        lit: 1.0,
        squash: 0.0,
    };

    /// Syllables of a voice at `db` dBFS, words apart, in a quiet room.
    fn voice(db: f32) -> Vec<f32> {
        const SYLLABLE: usize = 16 * 180;
        let mut audio = noise(-80.0, 16 * 2000);
        for (n, start) in [300, 480, 660, 1200, 1380].into_iter().enumerate() {
            let pitch = 110.0 + 12.0 * n as f32;
            let tone: Vec<f32> = (0..SYLLABLE)
                .map(|i| {
                    let t = i as f32 / 16000.0;
                    let swell = (std::f32::consts::PI * i as f32 / SYLLABLE as f32).sin();
                    let wave =
                        |k: i32| (std::f32::consts::TAU * pitch * k as f32 * t).sin() / k as f32;
                    swell.sqrt() * (1..12).map(wave).sum::<f32>()
                })
                .collect();
            let gain = 10f32.powf((db - crate::phrase::db(&tone)) / 20.0);
            for (sample, tone) in audio[16 * start..].iter_mut().zip(tone) {
                *sample += gain * tone;
            }
        }
        audio
    }

    /// A steady noise at `db` dBFS.
    fn noise(db: f32, samples: usize) -> Vec<f32> {
        let mut state = 12345u32;
        let gain = 10f32.powf(db / 20.0) * 3f32.sqrt();
        (0..samples)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                gain * ((state >> 8) as f32 / (1u32 << 23) as f32 - 1.0)
            })
            .collect()
    }

    /// Sends the sound at once, in the chunks of a microphone.
    struct Clip(Vec<f32>);
    impl Capture for Clip {
        fn start(&mut self, tx: AudioTx) -> crate::Result<Box<dyn CaptureGuard>> {
            for chunk in self.0.chunks(320) {
                tx.send(chunk.to_vec());
            }
            Ok(Box::new(Ended))
        }
    }
    struct Ended;
    impl CaptureGuard for Ended {}

    /// A yap of `audio` through the core and the `card`: whether the judge heard a speaker, and how wide the mouth
    /// is at the widest on the pictures.
    fn shown_for(card: &mut Card, audio: Vec<f32>) -> (bool, f32) {
        let chunks = audio.len() / 320;
        let config = Config::from_toml("engine.name = \"stub\"\nsounds.clicks = false").unwrap();
        let parts = Parts {
            config,
            load: Box::new(|| Ok(Config::default())),
            build: Box::new(move |cfg| {
                Ok((
                    crate::transcribe::build(cfg)?,
                    Box::new(Clip(audio.clone())),
                ))
            }),
            sink: Box::new(crate::typing::StdoutSink),
        };
        let bus = Bus::new();
        let events = bus.subscribe();
        let (handle, _) = crate::core::spawn(parts, bus).unwrap();
        handle.toggle();
        std::thread::sleep(crate::core::GESTURE);
        handle.toggle();
        card.reset();
        card.figure.picture(0.25);
        let (mut now, mut levels) = (Instant::now(), 0);
        let (mut heard, mut widest) = (false, 0f32);
        for event in events {
            if matches!(event, Event::State(State::Finishing)) {
                break;
            }
            if matches!(event, Event::Level(_)) {
                now += Duration::from_millis(20);
                levels += 1;
                card.tick(now, 0.02, true);
                widest = widest.max(card.figure.shown.as_ref().unwrap().1.open);
            }
            heard |= event == Event::Talking;
            card.event(&event, now);
        }
        assert_eq!(levels, chunks);
        (heard, widest)
    }

    #[test]
    fn the_mouth_opens_for_every_voice_the_judge_hears_and_for_no_steady_noise() {
        println!(
            "| dBFS | judge hears | first yap | second yap | steady noise |\n|---|---|---|---|---|"
        );
        let mut failed = Vec::new();
        for db in (-60..=-15).step_by(3) {
            let mut card = Card::new();
            let (heard, first) = shown_for(&mut card, voice(db as f32));
            let (_, second) = shown_for(&mut card, voice(db as f32));
            let (_, noise) = shown_for(&mut Card::new(), noise(db as f32, 16 * 2000));
            println!("| {db} | {heard} | {first:.2} | {second:.2} | {noise:.2} |");
            // A louder room than this passes for a voice until its floor is learnt.
            if heard && first.min(second) < 0.4 || db < -36 && noise > 0.0 {
                failed.push(db);
            }
            assert!(heard || db < -50, "the judge heard nothing at {db} dBFS");
        }
        assert!(failed.is_empty(), "at {failed:?} dBFS");
    }

    #[test]
    fn a_new_yap_begins_asleep_at_once_and_a_shock_shows() {
        let mut s = Stage::new();
        assert!(s.step(Instant::now(), DT, TALKS));
        s.reset();
        assert_eq!(s.shown.as_ref().unwrap().1, Face::default());
        s.shocked = true;
        assert!(s.step(Instant::now(), DT, Face::default()));
        assert_eq!(s.shown.as_ref().unwrap().1.oh, 1.0);
    }

    #[test]
    fn a_picture_that_comes_too_soon_after_the_last_waits_and_is_not_forgotten() {
        let (mut s, now) = (Stage::new(), Instant::now());
        assert!(s.step(now, DT, TALKS));
        assert!(!s.step(now + feel::PICTURE / 2, DT, Face::default()) && s.behind());
        assert!(s.step(now + feel::PICTURE, DT, Face::default()) && !s.behind());
        assert!(
            !s.step(now + feel::PICTURE * 2, DT, Face::default()),
            "at rest"
        );
    }

    #[test]
    fn a_picture_is_drawn_at_the_screens_scale_and_the_replaced_ones_are_given_back() {
        let mut s = Stage::new();
        s.draw();
        let size = |s: &Stage| s.shown.as_ref().unwrap().0.size(0).width.0;
        assert_eq!(size(&s), 144);
        s.picture(1.0);
        assert!(s.step(Instant::now(), DT, Face::default()));
        assert_eq!(size(&s), 72);
        assert_eq!(s.stale().len(), 1);
        assert!(s.stale().is_empty());
    }

    #[test]
    fn the_head_turns_only_beyond_the_dead_zone_and_never_past_full() {
        assert_eq!(facing(0.0), 0.0);
        assert_eq!(facing(DEAD_ZONE), 0.0);
        assert!(facing(DEAD_ZONE + 1.0) > 0.0 && facing(DEAD_ZONE + 1.0) < 0.01);
        assert_eq!((facing(REACH * 3.0), facing(-REACH * 3.0)), (1.0, -1.0));
        assert_eq!(
            (facing_y(-REACH_UP * 2.0), facing_y(REACH_DOWN * 2.0)),
            (-1.0, 1.0)
        );
        assert_eq!(facing_y(-DEAD_Y), 0.0);
    }

    #[test]
    fn the_head_springs_to_the_aim_without_overshoot_and_comes_to_rest_on_it() {
        for dt in [DT, 1.0] {
            let mut s = Stage::new();
            s.look(1.0, -0.5);
            let mut now = Instant::now();
            for _ in 0..60 {
                now += FRAME;
                let before = s.head.0;
                s.step(now, dt, Face::default());
                assert!(s.head.0 >= before && s.head.0 <= 1.0, "{}", s.head.0);
            }
            assert_eq!(s.head, (1.0, -0.5));
            let more = s.step(now + FRAME, dt, Face::default());
            assert!(!more, "at rest it asks for no picture");
        }
    }
}
