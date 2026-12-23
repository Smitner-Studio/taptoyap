//! The feel: how loud the sound is for the person who speaks, and how the lemon and its bars move with
//! it. Every number of it is in the block below. `feel.json` holds what must come out for a loud, a normal
//! and a quiet voice.
//!
//! It is told the loudness of each 20 ms and moves by that, not by the clock. It does not wait for the
//! phrase judge, which needs longer to be sure than a mouth may lag: a short noise moves it, a steady one
//! does not, but for a loud room in the first moments of a yap.

use super::lemon::Face;
use std::time::Duration;

// Hearing, in dB and dB a second.
/// Under this it is no room, but a microphone that has not begun, or a gap: it teaches nothing of the room.
const DEAD: f64 = -75.0;
/// But after so many of these in a row, once a sound has come, the microphone is one that falls silent between
/// the words, and what comes next is a voice.
const GATE: u32 = 3;
/// The first floor is never higher, so that somebody who speaks at once is heard at once.
const FIRST: f64 = -45.0;
/// The room's own noise falls at once and rises this fast.
const FLOOR_RISE: f64 = 3.0;
/// A sound is this far over the room, and never under `LEAST`.
const OVER: f64 = 9.0;
const LEAST: f64 = -60.0;
/// How loud a person is before anything is known of them, and the limits of it.
const TOP: f64 = -36.0;
const TOP_LIMITS: (f64, f64) = (-50.0, -12.0);
/// It goes this part of the way up in each louder 20 ms, and falls this fast while they speak.
const TOP_UP: f64 = 0.35;
const TOP_DOWN: f64 = 6.0;
/// So far under that the mouth is shut.
const RANGE: f64 = 20.0;

// The kick, 0 to 1: a little of the loudness, and a lot of what is over its own average of `SLOW` seconds.
const STEADY: f64 = 0.5;
const KICK: f64 = 1.5;
const SLOW: f64 = 0.18;

// The springs: how fast (radians a second), and how damped (1.0 never swings back).
const MOUTH: (f64, f64) = (34.0, 0.62);
const BODY: (f64, f64) = (24.0, 0.38);
const LEAN: (f64, f64) = (15.0, 0.5);
const BAR: (f64, f64) = (42.0, 0.5);
/// What a full kick does to the body: how far it stretches, and how far it leans, in radians.
const STRETCH: f64 = 0.065;
const SWAY: f64 = 0.075;
/// It leans to the other side at a new kick, this many seconds after the last time at the soonest.
const AGAIN: f64 = 0.16;

/// How high each bar may go. The middle one moves first, each next one outwards `LATE` steps later.
const WEIGHTS: [f64; BARS] = [0.55, 0.85, 0.65, 0.95, 1.0, 0.9, 0.7, 0.8, 0.5];
const LATE: usize = 4;
pub const BARS: usize = 9;

// The face, in seconds: of sound until it wakes, of quiet until it opens its eyes and until it sleeps,
// and how long each change takes.
const WAKES: f64 = 0.04;
const LISTENS: f64 = 0.5;
const SLEEPS: f64 = 1.5;
const FADE: f64 = 0.12;

// Drawing.
/// A frame while the voice moves something, and the lemon's new picture at most this often: a little under
/// two frames, because each picture costs some milliseconds of the thread that draws.
pub const FRAME: Duration = Duration::from_millis(16);
pub const PICTURE: Duration = Duration::from_millis(30);
/// The bars of a style, in pixels: how wide, how far apart, and the lowest and the highest.
pub struct Bars {
    pub wide: f32,
    pub gap: f32,
    pub low: f32,
    pub high: f32,
}
pub const FULL_BARS: Bars = Bars {
    wide: 3.0,
    gap: 3.0,
    low: 3.0,
    high: 20.0,
};
pub const MINIMAL_BARS: Bars = Bars {
    wide: 2.0,
    gap: 2.0,
    low: 3.0,
    high: 14.0,
};
/// The lemon's yellow, and the same asleep.
pub const BAR_LIT: [f32; 3] = [255.0, 210.0, 31.0];
pub const BAR_ASLEEP: [f32; 3] = [107.0, 86.0, 14.0];

// The line of words, one calm stream.
/// This part of the room stays free behind the last word, in each style: there a new word stands at once.
pub const FREE: f64 = 0.4;
pub const MINIMAL_FREE: f64 = 0.5;
/// The seconds over which the speed of the speech is taken, and over which the stream's own speed changes:
/// this one makes it calm.
pub const MEAN: f64 = 2.0;
pub const EASE: f64 = 0.35;
/// Pixels a second for each pixel it lags behind, and how much more of that once less than half of the free
/// place is left. So many pixels past its rest the speech carries it no further; it slows down as `EASE` says and
/// stops some way behind that.
pub const PULL: f64 = 1.0;
pub const HURRY: f64 = 5.0;
pub const BRAKE: f64 = 24.0;
/// The last word does not flow out at the left either: so much slower for each pixel nearer to the fade there.
pub const KEEP: f64 = 3.0;
/// The last word never ends closer to the right edge.
pub const MARGIN: f64 = 4.0;
/// A word that was taken back fades for so many seconds.
pub const WORD_OUT: f32 = 0.12;
/// The words fade over this many pixels at the left edge, or twice the line's way while that is less.
pub const EDGE: f32 = 28.0;

/// The sound that one `hear` stands for, and the step of the springs, in seconds.
pub const CHUNK: f64 = 0.02;
const STEP: f64 = 0.005;

/// One step of a critically damped spring of `rate` radians a second carrying `x` (moving at `v`) toward
/// `target` over `dt` seconds, in closed form so a long frame cannot make it overshoot. Closer than `there`
/// it lands exactly on the target.
pub fn spring(x: &mut f32, v: &mut f32, target: f32, rate: f32, there: f32, dt: f32) {
    let off = *x - target;
    let carry = *v + rate * off;
    let decay = (-rate * dt).exp();
    *x = target + (off + carry * dt) * decay;
    *v = (*v - rate * carry * dt) * decay;
    if (*x - target).abs() < there && v.abs() < there * rate {
        *x = target;
        *v = 0.0;
    }
}

/// How far it is, and how fast it moves.
#[derive(Clone, Copy, Default)]
struct Spring(f64, f64);

impl Spring {
    fn pull(&mut self, to: f64, (rate, damping): (f64, f64)) {
        self.1 += (rate * rate * (to - self.0) - 2.0 * damping * rate * self.1) * STEP;
        self.0 += self.1 * STEP;
        // Too little to see: at rest, so that nothing is drawn for it.
        if to == 0.0 && self.0.abs() < 0.001 && self.1.abs() < 0.03 {
            *self = Spring::default();
        }
    }
}

pub struct Feel {
    /// How loud this person is, and the room, in dBFS.
    top: f64,
    floor: Option<f64>,
    /// How many of the last 20 ms were `DEAD`, in a row.
    dead: u32,
    /// The loudness' slow average, and the kick.
    slow: f64,
    kick: f64,
    /// Seconds of sound, of quiet, and since it last changed sides.
    sound: f64,
    quiet: f64,
    since: f64,
    side: f64,
    mouth: Spring,
    body: Spring,
    lean: Spring,
    bars: [Spring; BARS],
    /// The kick at each of the last steps, the newest first.
    past: [f64; LATE * (BARS / 2) + 1],
    lit: f64,
    eyes: f64,
}

impl Default for Feel {
    fn default() -> Feel {
        Feel {
            top: TOP,
            floor: None,
            dead: 0,
            slow: 0.0,
            kick: 0.0,
            sound: 0.0,
            quiet: SLEEPS,
            since: AGAIN,
            side: 1.0,
            mouth: Spring::default(),
            body: Spring::default(),
            lean: Spring::default(),
            bars: Default::default(),
            past: Default::default(),
            lit: 0.0,
            eyes: 0.0,
        }
    }
}

impl Feel {
    /// Asleep, for the next yap of the same person.
    pub fn next(&self) -> Feel {
        Feel {
            top: self.top,
            ..Feel::default()
        }
    }

    /// The next 20 ms, by their level (RMS, 0.0 to 1.0); `None` when no sound comes any more.
    pub fn hear(&mut self, rms: Option<f32>) {
        self.take(rms.map(|rms| 10.0 * (f64::from(rms).powi(2) + 1e-9).log10()));
    }

    fn take(&mut self, db: Option<f64>) {
        let mut loud = 0.0;
        let mut on = false;
        let dead = db.is_some_and(|db| db < DEAD);
        self.dead = if dead { self.dead + 1 } else { 0 };
        if self.dead >= GATE {
            self.floor = self.floor.map(|_| DEAD);
        }
        if let Some(db) = db.filter(|_| !dead) {
            let floor = self.floor.map_or(FIRST, |f| f + FLOOR_RISE * CHUNK);
            let floor = floor.min(db);
            self.floor = Some(floor);
            on = db >= LEAST.max(floor + OVER);
            if on {
                let top = if db > self.top {
                    self.top + (db - self.top) * TOP_UP
                } else {
                    self.top - TOP_DOWN * CHUNK
                };
                self.top = top.clamp(TOP_LIMITS.0, TOP_LIMITS.1);
                loud = (1.0 + (db - self.top) / RANGE).clamp(0.0, 1.0);
            }
        }
        (self.sound, self.quiet) = if on {
            (self.sound + CHUNK, 0.0)
        } else {
            (0.0, self.quiet + CHUNK)
        };
        let kick = (STEADY * loud + KICK * (loud - self.slow).max(0.0)).clamp(0.0, 1.0);
        self.slow += (loud - self.slow) * (1.0 - (-CHUNK / SLOW).exp());
        self.since += CHUNK;
        if kick > 0.5 && self.kick <= 0.5 && self.since >= AGAIN {
            self.side = -self.side;
            self.since = 0.0;
        }
        self.kick = kick;
        for _ in 0..(CHUNK / STEP).round() as usize {
            self.step();
        }
    }

    fn step(&mut self) {
        self.past.rotate_right(1);
        self.past[0] = self.kick;
        self.mouth.pull(self.kick, MOUTH);
        self.body.pull(self.kick, BODY);
        self.lean.pull(self.kick * self.side, LEAN);
        for (i, bar) in self.bars.iter_mut().enumerate() {
            bar.pull(self.past[i.abs_diff(BARS / 2) * LATE] * WEIGHTS[i], BAR);
        }
        let by = STEP / FADE;
        let go = |x: f64, up| (if up { x + by } else { x - by }).clamp(0.0, 1.0);
        let awake = self.sound >= WAKES || (self.lit > 0.0 && self.quiet < SLEEPS);
        self.lit = go(self.lit, awake);
        self.eyes = go(self.eyes, self.lit > 0.0 && self.quiet >= LISTENS);
    }

    /// Asleep, and nothing swings any more.
    pub fn still(&self) -> bool {
        self.lit == 0.0
            && self.eyes == 0.0
            && self.past.iter().all(|kick| *kick == 0.0)
            && [self.mouth, self.body, self.lean]
                .iter()
                .chain(&self.bars)
                .all(|s| s.0 == 0.0 && s.1 == 0.0)
    }

    /// The face it makes, to the front. A `calm` body neither stretches nor leans.
    pub fn face(&self, calm: bool) -> Face {
        let body = if calm { 0.0 } else { 1.0 };
        Face {
            open: self.mouth.0.clamp(0.0, 1.0) as f32,
            squash: (-STRETCH * body * self.body.0.clamp(-0.6, 1.15)) as f32,
            tilt: (SWAY * body * self.lean.0) as f32,
            eyes: self.eyes as f32,
            lit: self.lit as f32,
            ..Face::default()
        }
    }

    /// How high each bar stands, 0.0 to 1.0.
    pub fn bars(&self) -> [f32; BARS] {
        self.bars.map(|bar| bar.0.clamp(0.0, 1.0) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_moves_as_the_table_says_for_a_loud_a_normal_and_a_quiet_voice() {
        #[derive(serde::Deserialize)]
        struct Table {
            /// `out` holds every so many of the 20 ms.
            every: usize,
            #[serde(rename = "in")]
            sound: Vec<f64>,
            voices: Vec<Voice>,
        }
        #[derive(serde::Deserialize)]
        struct Voice {
            gain: f64,
            /// open, squash, tilt, eyes, lit and the bars.
            out: Vec<Vec<f64>>,
        }
        let table: Table = serde_json::from_str(include_str!("feel.json")).unwrap();
        for voice in &table.voices {
            let mut feel = Feel::default();
            let mut out = voice.out.iter();
            for (i, db) in table.sound.iter().enumerate() {
                let db = ((db + voice.gain) * 100.0).round() / 100.0;
                feel.take(Some(db.max(-90.0)));
                if (i + 1) % table.every != 0 {
                    continue;
                }
                let f = feel.face(false);
                let got = [f.open, f.squash, f.tilt, f.eyes, f.lit];
                let got = got.into_iter().chain(feel.bars()).map(f64::from);
                let want = out.next().unwrap();
                assert_eq!(want.len(), 5 + BARS);
                assert!(
                    got.clone().zip(want).all(|(g, w)| (g - w).abs() <= 0.01),
                    "{} dB, chunk {i}: {:?}, not {want:?}",
                    voice.gain,
                    got.collect::<Vec<_>>()
                );
            }
            assert!(out.next().is_none());
        }
    }

    #[test]
    fn it_sleeps_after_the_sound_and_knows_the_person_at_the_next_yap() {
        let mut feel = Feel::default();
        assert!(feel.still());
        feel.take(Some(-70.0));
        for _ in 0..200 {
            feel.take(Some(-52.0));
        }
        assert!(!feel.still());
        for _ in 0..125 {
            feel.hear(None);
        }
        assert!(feel.still(), "2.5 s after the last sound");
        let next = feel.next();
        assert!(next.still() && next.top < TOP && next.floor.is_none());
    }

    /// What each fault of a microphone or a room does: for how many of the 20 ms the mouth is open, when it
    /// first is, and whether the lemon is awake at the end.
    #[test]
    fn a_microphone_that_begins_or_drops_out_is_no_voice_and_who_speaks_at_once_is_seen() {
        let room = |n: usize, db: f64| {
            (0..n)
                .map(|i| db + 1.5 * (i as f64 * 1.7).sin())
                .collect::<Vec<_>>()
        };
        let talk = |n: usize, voice: f64, gap: f64| {
            let db = |i: usize| match i % 12 {
                0..8 => voice + 3.0 * (i as f64).sin(),
                _ => gap,
            };
            (0..n).map(db).collect::<Vec<_>>()
        };
        for (name, sound, want) in [
            (
                "near-silence, then a steady room",
                [vec![-90.0, -90.0, -85.7], room(500, -42.0)].concat(),
                (0, None, false),
            ),
            (
                "a dropout in a steady room",
                [room(100, -42.0), vec![-90.0; 2], room(400, -42.0)].concat(),
                (0, None, false),
            ),
            (
                "earbuds, silent between the words",
                [vec![-90.0; 10], talk(200, -30.0, -90.0)].concat(),
                (144, Some(11), true),
            ),
            (
                "speaks at once",
                talk(200, -30.0, -58.0),
                (144, Some(1), true),
            ),
            (
                "speaks at once after near-silence",
                [vec![-90.0, -90.0, -86.0], talk(200, -30.0, -58.0)].concat(),
                (144, Some(4), true),
            ),
            (
                "silent for 300 ms, then a steady room",
                [vec![-90.0; 15], room(500, -42.0)].concat(),
                (0, None, false),
            ),
            (
                "a quiet voice, silent between the words",
                [vec![-90.0; 10], talk(200, -42.0, -90.0)].concat(),
                (135, Some(23), true),
            ),
            // The price of hearing a voice after a silence, and of hearing who speaks at once.
            (
                "a dropout of 200 ms in a loud room",
                [room(100, -42.0), vec![-90.0; 10], room(400, -42.0)].concat(),
                (399, Some(111), true),
            ),
            ("a loud room", room(500, -36.0), (17, Some(1), false)),
        ] {
            let mut feel = Feel::default();
            let (mut open, mut first) = (0, None);
            for (i, db) in sound.into_iter().enumerate() {
                feel.take(Some(db));
                if feel.face(false).open > 0.3 {
                    open += 1;
                    first.get_or_insert(i);
                }
            }
            assert_eq!((open, first, feel.lit > 0.0), want, "{name}");
        }
    }

    #[test]
    fn a_calm_body_stays_in_its_shape_while_the_mouth_and_the_bars_move() {
        let mut feel = Feel::default();
        for db in [-80.0, -30.0, -30.0, -30.0, -30.0] {
            feel.take(Some(db));
        }
        let (calm, lively) = (feel.face(true), feel.face(false));
        assert_eq!((calm.squash, calm.tilt), (0.0, 0.0));
        assert!(lively.squash != 0.0 && lively.tilt != 0.0);
        assert!(calm.open > 0.5 && feel.bars()[BARS / 2] > 0.5);
    }
}
