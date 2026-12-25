//! The phrase judge: the one place that decides what is speech and when the yap has gone quiet,
//! on the core's thread over every chunk, with no model and no I/O.
//!
//! The idea and the numbers are Hex's (`pause_segmenter.rs`, MIT): 20 ms frames; an energy floor
//! that drops at once and rises 3 dB a second; speech is 12 dB over the floor, or 4 dB if it is voiced,
//! so a fan or a copier behind the speaker does not hide the words. A phrase is sealed
//! on the first frame that is not speech after a 400 ms pause, never inside the next word, or at
//! 8 s in the middle of the longest pause (over 40 ms) of its last two seconds, else at the
//! quietest frame there. The engines read each phrase whole.
//!
//! A piece is words only if it holds a run of speech of at least `WORDS_RUN` (180 ms, small gaps
//! bridged) above `SPEECH_MIN_DB` that is voiced in part: a vowel is periodic at a pitch, a breath
//! or room noise is not, however loud and long, and a model fed them writes "Thank you." out of
//! nothing. Short words alone are not read. A phrase is kept only up to
//! its last run of talking (and a tick's length): what follows is not the speaker's.
//!
//! What the pop-up shows is judged apart (`Phrases::shown`), and more strictly: a song in the room that
//! passes for a few words would stand there as finished words until the yap ends. So there a voice must
//! also stand clear of the room as it sounds in the pauses, where a song goes on. A song that begins after
//! quiet pauses passes. It is not held against the speaker's own loudest words, which would hide it: people
//! say one phrase 14 dB under another, and those would be hidden with it.
//!
//! The yap is quiet while the speaker is not talking: a run of speech of at least 100 ms (short
//! words between long ones make it) not 20 dB or more under the yap's own words. Breath, clicks and
//! a television that far under do not hold the yap open; sound within 20 dB does, until a tap.

use crate::SAMPLE_RATE;
use std::ops::Range;
use std::time::Duration;

const FRAME: usize = (SAMPLE_RATE / 50) as usize; // 20 ms
const SPEECH_OVER_FLOOR_DB: f32 = 12.0;
const FLOOR_RISE_DB_PER_FRAME: f32 = 3.0 / 50.0;
/// Absolute level speech must reach, so a very quiet room's relative floor cannot let breath pass.
const SPEECH_MIN_DB: f32 = -55.0;
const PAUSE_FRAMES: usize = 400 / 20;
/// The pop-up's phrase goes on over a longer pause: a quiet word between two pauses is no phrase of its own
/// and would never be seen.
const SHOWN_PAUSE: Duration = Duration::from_millis(800);
/// Non-speech frames bridged inside a run (the dips between syllables).
const RUN_GAP: usize = 2;
/// Audio kept from before the first speech, so an onset is not clipped.
const PREROLL: usize = 300 * SAMPLE_RATE as usize / 1000;
/// A piece this long is cut in a pause of its last two seconds (else at the quietest frame).
const MAX_PIECE: usize = 8 * SAMPLE_RATE as usize;
const CUT_WINDOW: usize = 100; // frames: the last two seconds
/// The pitch lags a vowel is searched for: 400 Hz down to 60 Hz.
const PITCH_LAGS: std::ops::RangeInclusive<usize> = 40..=267;
/// A frame is voiced when the audio of the last 60 ms repeats itself at a pitch lag this well (the
/// normalized autocorrelation): clean vowels measure 0.7 to 1, a breath's noise 0.4 at most.
const VOICED_MIN_R: f32 = 0.6;
const VOICING_WINDOW: usize = 3 * FRAME;
/// A run of speech this long, 100 ms, is talking for the end of the yap, not a click or a tick.
const TALKING_RUN: usize = 5;
/// What ends the pop-up's phrase: 40 ms of speech, so that no single frame of noise does.
const SHOWN_END_RUN: usize = 2;
/// A piece is words if it holds a run of speech this long, 180 ms (a cough or a click is shorter),
const WORDS_RUN: usize = 180 / 20;
/// with this many of its frames voiced (a short word has several).
const WORDS_VOICED: usize = 5;
/// How far over the floor a voiced frame is speech. In a steady noise only the peaks of speech are 12 dB over
/// it, too short to make a run, so a voiced frame needs less: noise itself has no pitch.
const VOICE_OVER_FLOOR_DB: f32 = 4.0;
/// For the pop-up a voiced frame must also be this far over the room.
const CLEAR_OF_ROOM_DB: f32 = 10.0;
/// The room is what is heard from 200 ms after the last speech on, once its echo is gone: a mean over the
/// last two seconds or so of that.
const ROOM_AFTER: usize = 200 / 20;
const ROOM_FRAMES: usize = 100;
/// Speech this far under the yap's own words is not the speaker (breath is 25 dB or more under).
const NEAR_WORDS_DB: f32 = 20.0;
/// An engine that reads a yap in parts gets one once this much was said, at the next pause of half a second. Measured with
/// Cohere on 307 speeches: no more wrong words than read at once. A cut can put a full stop where none belongs: 1.0 wrong
/// sentence ends in 100 words, read at once 0.9, in parts from 10 s on 1.5.
const PART: usize = SAMPLE_RATE as usize * 20;
const PART_PAUSE: usize = SAMPLE_RATE as usize / 2;
/// Nor is a part longer than this without such a pause: the library cuts a longer sound itself, in its quietest place.
pub const PART_MOST: usize = SAMPLE_RATE as usize * 35;
/// Less talking than this is not read by itself, neither a part nor the end: for a mere word Cohere can add a "Thank you.".
const PART_LEAST: usize = SAMPLE_RATE as usize * 2;
/// The mean of the yap's word levels is a plain average of its first frames, then slower.
const WORDS_DB_FRAMES: usize = 50;

/// Where in the sound of a yap that is over there is something to read.
#[derive(Default)]
pub struct Spans {
    /// The phrases, in order.
    pub speech: Vec<Range<usize>>,
    /// The parts to read as they are, each with a phrase in it, from the start on without a gap.
    pub parts: Vec<Range<usize>>,
    /// Where they end: what follows is cut by the engine as it needs, or is the quiet room (`left` is empty).
    pub rest: usize,
}

impl Spans {
    /// The phrases after the parts, by their place in the sound that is left there.
    pub fn left(&self) -> Vec<Range<usize>> {
        let late = self.speech.iter().filter(|phrase| phrase.end > self.rest);
        late.map(|phrase| phrase.start.max(self.rest) - self.rest..phrase.end - self.rest)
            .collect()
    }
}

/// One yap's audio, judged: the phrases sealed so far, the open piece, and how long it has been
/// quiet. A phrase is told as its place in all that was pushed, in samples.
#[derive(Default)]
pub struct Phrases {
    /// The pause that ends a phrase, in frames, if this judges what is shown while the yap runs.
    shown: Option<usize>,
    /// Every sealed piece that holds words, in order.
    sealed: Vec<Range<usize>>,
    /// The open piece: the last of the `heard` samples judged so far.
    piece: Vec<f32>,
    heard: usize,
    /// The parts that are over, each with `PART_LEAST` of talking in it, and where the next one begins.
    parts: Vec<Range<usize>>,
    from: usize,
    /// Per 20 ms frame of `piece`: its level and whether it was speech.
    frames: Vec<(f32, bool, bool)>,
    partial: Vec<f32>,
    floor_db: Option<f32>,
    run: usize,
    /// Voiced frames in the current run.
    voiced_in_run: usize,
    gap: usize,
    best_run: usize,
    quiet_run: usize,
    any_speech: bool,
    /// Frames since the speaker last talked (since the start, if never).
    quiet: usize,
    /// The end of the last frame that stood out of the room as speech does, however faint: a soft word may be there.
    sounded: usize,
    /// Where the frames begin in which the speaker talked.
    talk: Vec<usize>,
    /// Mean level of the yap's words, in dB, and how many frames have moved it.
    words_db: Option<f32>,
    words_n: usize,
    /// Mean level of the room in the pauses, in dB, and how many frames have moved it.
    room_db: Option<f32>,
    room_n: usize,
}

impl Phrases {
    /// The judge of what the pop-up shows.
    pub fn shown() -> Phrases {
        Phrases::shown_after(SHOWN_PAUSE)
    }

    /// The same judge for an app that ends its phrases after a `pause` of its own.
    pub fn shown_after(pause: Duration) -> Phrases {
        Phrases {
            shown: Some(pause.as_millis() as usize / 20),
            ..Default::default()
        }
    }

    /// Feed audio. `deaf` marks it as not speech however loud it is: the listening click, which
    /// must not read as words or as the end of the quiet, but is still kept, so no first word is
    /// lost to it.
    pub fn push(&mut self, samples: &[f32], deaf: bool) {
        // Taken out so each frame is a slice of it, not a copy; the tail that is not a whole frame
        // goes back for the next push.
        let mut partial = std::mem::take(&mut self.partial);
        partial.extend_from_slice(samples);
        let (frames, _) = partial.as_chunks::<FRAME>();
        let whole = frames.len() * FRAME;
        for frame in frames {
            let level = db(frame);
            let over = level - self.floor(level);
            self.piece.extend_from_slice(frame);
            self.heard += FRAME;
            let loud = !deaf && level >= SPEECH_MIN_DB;
            let tail = self.piece.len().saturating_sub(VOICING_WINDOW);
            let tone = over >= VOICE_OVER_FLOOR_DB && voiced(&self.piece[tail..]);
            if tone || over >= SPEECH_OVER_FLOOR_DB {
                self.sounded = self.heard;
            }
            let voiced = loud && tone && (self.shown.is_none() || self.clear(level, over));
            let speech = voiced || (loud && over >= SPEECH_OVER_FLOOR_DB);
            self.frames.push((level, speech, voiced));
            self.count(speech, voiced);
            if !deaf && self.quiet_run > ROOM_AFTER {
                self.hear_room(level);
            }
            self.quiet = if self.talking(speech, level) {
                0
            } else {
                self.quiet + 1
            };
            if self.quiet == 0 {
                self.talk.push(self.heard - FRAME);
            }
            if !self.any_speech && self.piece.len() > PREROLL {
                // Still no speech: keep only the pre-roll.
                let cut = self.piece.len() - PREROLL;
                self.piece.drain(..cut);
                self.frames.drain(..cut / FRAME);
            }
            // The first frames of the next word still count as quiet: only a frame that is not
            // speech seals, or the word would be cut.
            let paused = if self.words() {
                self.quiet
            } else {
                self.quiet_run
            };
            let pause = self.shown.unwrap_or(PAUSE_FRAMES);
            if self.any_speech && !speech && paused >= pause {
                self.seal();
            } else if self.piece.len() >= MAX_PIECE {
                self.cut_quietest();
            }
            self.cut_part();
        }
        partial.drain(..whole);
        self.partial = partial;
    }

    /// How many samples were pushed.
    pub fn pushed(&self) -> usize {
        self.heard + self.partial.len()
    }

    /// How many of them, the last ones, may be in a phrase still to come.
    pub fn loose(&self) -> usize {
        self.piece.len() + self.partial.len()
    }

    /// The phrases sealed so far.
    pub fn sealed(&self) -> &[Range<usize>] {
        &self.sealed
    }

    /// The open piece up to its last word, if it holds words (for a tentative guess): the very sound that
    /// is sealed if nothing more is said.
    pub fn open(&self) -> Option<Range<usize>> {
        self.words().then(|| self.kept())
    }

    /// Where the kept part of the open piece lies (`spoken`).
    fn kept(&self) -> Range<usize> {
        let start = self.heard - self.piece.len();
        start..start + self.spoken()
    }

    /// Whether nothing has been said since the end of `open`.
    pub fn paused(&self) -> bool {
        self.spoken() < self.piece.len()
    }

    /// Whether anybody has said words yet.
    pub fn spoke(&self) -> bool {
        !self.sealed.is_empty() || self.words()
    }

    /// How long the yap has been quiet: no run of words since this long ago.
    pub fn quiet(&self) -> Duration {
        Duration::from_millis(self.quiet as u64 * 20)
    }

    /// Whether the chunk of `chunk` samples just pushed holds speech: the quiet is shorter than it.
    pub fn chunk_talking(&self, chunk: usize) -> bool {
        self.quiet() < Duration::from_secs_f64(chunk as f64 / f64::from(SAMPLE_RATE))
    }

    /// The yap's speech for the final reading: every phrase, the open piece last if it holds
    /// words. The quiet before the first word and the quiet that ended the yap are in none.
    fn speech(&mut self) -> Vec<Range<usize>> {
        self.seal();
        std::mem::take(&mut self.sealed)
    }

    /// The parts that are over, for an engine that reads them while the yap goes on.
    pub fn parts(&self) -> &[Range<usize>] {
        &self.parts
    }

    /// The yap is over: where in it to read. If nothing but the room was heard after the last cut, the parts are all there
    /// is, and what was read of them stands. Else the end goes to the engine together with the parts before it, until there is
    /// enough speech in it and its first phrase fits into one piece with the quiet around it. So all of the sound is read
    /// that is read of a yap without parts: a soft last word, no speech to this judge, too.
    pub fn ended(&mut self) -> Spans {
        let (speech, end) = (self.speech(), self.pushed());
        let (mut parts, mut rest) = (std::mem::take(&mut self.parts), self.from);
        while let Some(last) = parts.last() {
            let late: Vec<_> = speech.iter().filter(|p| p.end > rest).collect();
            if late.is_empty() && self.sounded <= rest {
                break;
            }
            let first = late.get(1).map_or(end, |second| second.start) - rest;
            let enough = !late.is_empty() && self.talked(rest..end) >= PART_LEAST;
            if enough && first <= PART_MOST {
                break;
            }
            rest = last.start;
            parts.pop();
        }
        Spans {
            speech,
            parts,
            rest,
        }
    }

    /// End a part, if it is time (`PART`): in the middle of the pause, or without one where the open phrase begins. After
    /// `PART_MOST` with less talking than `PART_LEAST` there is no more part: the rest is read when the yap is over.
    fn cut_part(&mut self) {
        let len = self.heard - self.from;
        let last = self.sealed.last().filter(|p| p.end > self.from);
        let Some(last) = last.filter(|_| (PART..=PART_MOST).contains(&len)) else {
            return;
        };
        // A phrase is kept with `TALKING_RUN` of the pause behind it.
        let pause = (self.heard + TALKING_RUN * FRAME - last.end).min(self.quiet * FRAME);
        let cut = if pause >= PART_PAUSE && !self.words() {
            self.heard - pause / 2
        } else if len + FRAME > PART_MOST {
            self.heard - self.piece.len()
        } else {
            return;
        };
        if self.talked(self.from..cut) >= PART_LEAST {
            self.parts.push(self.from..cut);
            self.from = cut;
        }
    }

    /// For how long the speaker talked there. A phrase can be much longer: noise before a word is in it.
    fn talked(&self, span: Range<usize>) -> usize {
        let frames = self.talk.iter().filter(|&&at| span.contains(&at));
        frames.count() * FRAME
    }

    /// Close the open piece: kept as a phrase if it holds words, else dropped. Starts a new piece.
    fn seal(&mut self) {
        if self.words() {
            self.sealed.push(self.kept());
        }
        self.piece.clear();
        self.frames.clear();
        self.clear_counts();
    }

    /// The piece has run too long: seal it in the middle of the longest pause in its last two
    /// seconds (after the quietest frame if there is no pause) and keep the rest as the start of
    /// the next. Cutting inside a word leaves a fragment the model hears as "Thank you."
    fn cut_quietest(&mut self) {
        let from = self.frames.len().saturating_sub(CUT_WINDOW);
        let at = longest_pause_middle(&self.frames[from..])
            .map(|i| from + i)
            .or_else(|| {
                // Reversed, so a tie between equally quiet frames goes to the latest.
                (from..self.frames.len())
                    .rev()
                    .min_by(|a, b| self.frames[*a].0.total_cmp(&self.frames[*b].0))
                    .map(|i| i + 1)
            })
            .unwrap_or(self.frames.len());
        let start = self.kept().start;
        self.piece.drain(..at * FRAME);
        let rest_frames = self.frames.split_off(at);
        let words = self.words();
        let first = start..start + self.spoken();
        self.frames = rest_frames;
        self.clear_counts();
        for i in 0..self.frames.len() {
            let (_, speech, voiced) = self.frames[i];
            self.count(speech, voiced);
        }
        if words {
            self.sealed.push(first);
        }
    }

    /// Whether this frame is the speaker still talking, for the end of the yap. The level is a
    /// mean over the yap's words, kept across pieces: every word frame moves it at first, so a laugh
    /// before the dictation is averaged out, then only frames near it do, so a loud sound cannot
    /// drag it up or a faint one down.
    fn talking(&mut self, speech: bool, level: f32) -> bool {
        if speech && self.run >= WORDS_RUN {
            let mean = self.words_db.unwrap_or(level);
            if self.words_n < WORDS_DB_FRAMES || (level - mean).abs() <= NEAR_WORDS_DB {
                self.words_n += 1;
                let rate = self.words_n.min(WORDS_DB_FRAMES) as f32;
                self.words_db = Some(mean + (level - mean) / rate);
            }
        }
        speech
            && self.run >= TALKING_RUN
            && self
                .words_db
                .is_some_and(|mean| level >= mean - NEAR_WORDS_DB)
    }

    /// How many samples of the piece are kept: all but what follows its last run of talking (`TALKING_RUN` of speech,
    /// small gaps bridged, with `WORDS_VOICED` frames of it voiced), but for a tick's length. A piece is words or
    /// not as a whole and is then read whole, so a click, a breath or an earbud's thump that rides on real
    /// words (the tap that ends the yap comes within the pause that seals it) is read with
    /// them, and the model writes "Okay." or "Thank you." for it. A sound with no pitch, however long
    /// and loud, is not talking here, as it is not words. The pop-up's piece ends with its last speech of
    /// any kind (40 ms of it): many a last word ends without a pitch, and a wrong word there is typed only if the
    /// final reading fails.
    fn spoken(&self) -> usize {
        let (least, least_voiced) = if self.shown.is_some() {
            (SHOWN_END_RUN, 0)
        } else {
            (TALKING_RUN, WORDS_VOICED)
        };
        let (mut run, mut voiced, mut gap, mut end) = (0, 0, 0, None);
        for (i, &(_, speech, is_voiced)) in self.frames.iter().enumerate() {
            if speech {
                (run, gap) = (run + 1, 0);
                voiced += usize::from(is_voiced);
                if run >= least && voiced >= least_voiced {
                    end = Some(i + 1);
                }
            } else {
                gap += 1;
                if gap > RUN_GAP {
                    (run, voiced) = (0, 0);
                }
            }
        }
        let len = self.frames.len() * FRAME;
        end.map_or(len, |end| len.min((end + TALKING_RUN) * FRAME))
    }

    /// Whether the open piece holds words.
    fn words(&self) -> bool {
        self.best_run >= WORDS_RUN
    }

    /// Whether a frame stands clear of the room; before the room has been heard, of the floor.
    fn clear(&self, level: f32, over: f32) -> bool {
        self.room_db.map_or(over >= SPEECH_OVER_FLOOR_DB, |room| {
            level >= room + CLEAR_OF_ROOM_DB
        })
    }

    fn hear_room(&mut self, level: f32) {
        self.room_n = ROOM_FRAMES.min(self.room_n + 1);
        let mean = self.room_db.unwrap_or(level);
        self.room_db = Some(mean + (level - mean) / self.room_n as f32);
    }

    fn clear_counts(&mut self) {
        self.run = 0;
        self.voiced_in_run = 0;
        self.gap = 0;
        self.best_run = 0;
        self.quiet_run = 0;
        self.any_speech = false;
    }

    /// `best_run` is the longest run that holds voiced frames: a run of breath is not one.
    fn count(&mut self, speech: bool, voiced: bool) {
        if speech {
            self.any_speech = true;
            self.quiet_run = 0;
            self.gap = 0;
            self.run += 1;
            self.voiced_in_run += usize::from(voiced);
            if self.voiced_in_run >= WORDS_VOICED {
                self.best_run = self.best_run.max(self.run);
            }
        } else {
            self.quiet_run += 1;
            self.gap += 1;
            if self.gap > RUN_GAP {
                self.run = 0;
                self.voiced_in_run = 0;
            }
        }
    }

    /// The level of the room, `db` being the newest frame's.
    fn floor(&mut self, db: f32) -> f32 {
        let floor = match self.floor_db {
            None => db,
            Some(f) if db < f => db,
            Some(f) => f + FLOOR_RISE_DB_PER_FRAME,
        };
        self.floor_db = Some(floor);
        floor
    }
}

/// The middle of the longest stretch of non-speech frames (the latest, on a tie), if any is longer
/// than `RUN_GAP` (a shorter one is a dip inside a word).
fn longest_pause_middle(frames: &[(f32, bool, bool)]) -> Option<usize> {
    let (mut best, mut start) = (None::<(usize, usize)>, 0);
    for i in 0..=frames.len() {
        if i < frames.len() && !frames[i].1 {
            continue;
        }
        let len = i - start;
        if len > RUN_GAP && best.is_none_or(|(l, _)| len >= l) {
            best = Some((len, start));
        }
        start = i + 1;
    }
    best.map(|(len, start)| start + len / 2)
}

/// Whether `audio` (the last 60 ms) repeats itself at some pitch lag: the best normalized
/// autocorrelation over `PITCH_LAGS` reaches `VOICED_MIN_R`. Too short to hold a lag twice is not.
fn voiced(audio: &[f32]) -> bool {
    let n = audio.len();
    PITCH_LAGS.take_while(|lag| lag + 100 < n).any(|lag| {
        let (a, b) = (&audio[..n - lag], &audio[lag..]);
        let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        let (xx, yy): (f32, f32) = (a.iter().map(|x| x * x).sum(), b.iter().map(|y| y * y).sum());
        dot >= VOICED_MIN_R * (xx * yy).sqrt()
    })
}

/// The level of some sound, in dBFS.
pub fn db(frame: &[f32]) -> f32 {
    let mean = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    10.0 * mean.max(1e-12).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: usize = SAMPLE_RATE as usize / 1000;

    fn tone(ms: usize, amp: f32) -> Vec<f32> {
        (0..ms * MS).map(|i| amp * (i as f32 * 0.3).sin()).collect()
    }

    /// A tone at about -20 dBFS: the stand-in for speech.
    fn voice(ms: usize) -> Vec<f32> {
        tone(ms, 0.14)
    }

    /// Room noise at about -60 dBFS.
    fn room(ms: usize) -> Vec<f32> {
        (0..ms * MS)
            .map(|i| 0.001 * (i as f32 * 1.7).sin())
            .collect()
    }

    /// Breath: bursts of 100 ms at about -45 dBFS every 400 ms, quiet room between.
    fn breath(ms: usize) -> Vec<f32> {
        (0..ms * MS)
            .map(|i| {
                let burst = (i / (100 * MS)).is_multiple_of(4);
                let amp = if burst { 0.008 } else { 0.001 };
                amp * (i as f32 * 1.1).sin()
            })
            .collect()
    }

    /// Breath: noise that is not at a pitch, `ms` long at an amplitude of `amp` (0.03 is about
    /// -30 dBFS), smoothed a little so it is low and soft as a breath is.
    fn blow(ms: usize, amp: f32) -> Vec<f32> {
        let (mut state, mut y) = (12345u32, 0.0f32);
        (0..ms * MS)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                let white = (state >> 8) as f32 / (1u32 << 23) as f32 - 1.0;
                y += 0.4 * (white - y);
                amp * 3.0 * y
            })
            .collect()
    }

    /// A 20 ms tick at the level of speech every 100 ms.
    fn clicks(ms: usize) -> Vec<f32> {
        (0..ms / 100)
            .flat_map(|_| [voice(20), room(80)].concat())
            .collect()
    }

    /// Talk in the next room: 300 ms at about -45 dBFS, 100 ms of room, over and over.
    fn babble(ms: usize) -> Vec<f32> {
        (0..ms / 400)
            .flat_map(|_| {
                let talk = (0..300 * MS).map(|i| 0.008 * (i as f32 * 0.9).sin());
                talk.chain(room(100)).collect::<Vec<_>>()
            })
            .collect()
    }

    fn run(seg: &mut Phrases, parts: &[Vec<f32>]) {
        for p in parts {
            seg.push(p, false);
        }
    }

    #[test]
    fn the_size_of_the_chunks_does_not_change_what_is_heard() {
        let audio = [room(300), voice(900), room(800), voice(500), room(1000)].concat();
        let mut whole = Phrases::default();
        whole.push(&audio, false);
        // 7 ms chunks never line up with the 20 ms frames.
        let mut pieces = Phrases::default();
        for chunk in audio.chunks(7 * MS) {
            pieces.push(chunk, false);
        }
        assert_eq!(pieces.sealed(), whole.sealed());
        assert_eq!(pieces.quiet(), whole.quiet());
    }

    #[test]
    fn a_pause_seals_the_phrase_before_it() {
        let mut seg = Phrases::default();
        run(
            &mut seg,
            &[room(300), voice(900), room(800), voice(500), room(1000)],
        );
        let sealed = seg.sealed();
        assert_eq!(sealed.len(), 2, "two phrases, each sealed at its pause");
        // Each lies where it was said, with less than the pause after it.
        assert!(sealed[0].start <= 300 * MS && (1200 * MS..2000 * MS).contains(&sealed[0].end));
        assert!((1200 * MS..=2000 * MS).contains(&sealed[1].start));
        assert!((2500 * MS..3500 * MS).contains(&sealed[1].end));
    }

    #[test]
    fn a_short_pause_does_not_split_a_phrase_nor_is_it_sealed_inside_the_next_word() {
        // The last two are nearly 400 ms: the next word's first frames still count as quiet, and
        // a seal on one of them would cut the word.
        for pause in [300, 340, 380] {
            let mut seg = Phrases::default();
            run(
                &mut seg,
                &[room(300), voice(900), room(pause), voice(600), room(1000)],
            );
            assert_eq!(seg.sealed().len(), 1, "a pause of {pause} ms");
        }
    }

    #[test]
    fn silence_and_a_blip_are_not_words() {
        let mut seg = Phrases::default();
        run(&mut seg, &[room(3000), voice(60), room(2000)]);
        assert!(seg.sealed().is_empty());
        assert!(seg.speech().is_empty());
    }

    #[test]
    fn only_words_count_as_having_spoken() {
        let mut p = Phrases::default();
        for sound in [room(1000), breath(600), tone(40, 0.5), room(1000)] {
            p.push(&sound, false);
            assert!(!p.spoke());
        }
        p.push(&voice(600), false);
        assert!(p.spoke());
        p.push(&room(4000), false);
        assert!(p.spoke());
    }

    #[test]
    fn the_yap_goes_quiet_when_the_speaker_stops_whatever_else_is_heard() {
        // Each is speech to the floor, within 400 ms of the last word, but not the speaker. Breath
        // and clicks are no words; babble in runs long enough to be words is read, as on main. The
        // words come first for longer than the mean's first 50 frames, 1 s.
        for (noise, words) in [
            (breath(4000), false),
            (clicks(4000), false),
            (babble(4000), true),
        ] {
            let mut seg = Phrases::default();
            run(&mut seg, &[room(300), voice(1600), noise]);
            // The tick that touches the last word is still part of it.
            assert!(
                seg.quiet() >= Duration::from_millis(3900),
                "{:?}",
                seg.quiet()
            );
            // The phrase ends at the pause, not carrying the noise into its reading.
            assert!(seg.sealed()[0].len() < 2400 * MS);
            assert_eq!(
                seg.sealed().len() == 1,
                !words,
                "{} phrases",
                seg.sealed().len()
            );
            assert!(seg.open().is_none(), "nothing is left open");
        }
    }

    /// What the microphone hears of the key or tap that ends a yap, synthesised (no recording of
    /// one exists here): a key's tick, two presses 200 ms apart (a double-tap of Super), and an
    /// earbud's thump. Levels are a guess of what a desk microphone sees, -25 to -26 dBFS.
    fn endings() -> Vec<(&'static str, Vec<f32>)> {
        vec![
            ("key", tone(30, 0.05)),
            (
                "two keys",
                [tone(30, 0.05), room(170), tone(30, 0.05)].concat(),
            ),
            ("earbud thump", tone(80, 0.05)),
        ]
    }

    #[test]
    fn the_sound_that_ends_the_yap_is_not_read_with_the_last_words() {
        // The yap ends while the last piece is still open (a tap within 400 ms of the last
        // word): the piece holds words, so it is read whole, and a model told to read a click
        // writes "Okay." or "Thank you." for it.
        for (name, ending) in endings() {
            for gap in [150, 300] {
                let mut seg = Phrases::default();
                run(
                    &mut seg,
                    &[room(300), voice(1600), room(gap), ending.clone()],
                );
                let speech = seg.speech();
                assert_eq!(speech.len(), 1, "{name}, {gap} ms after the words");
                // The pre-roll, the words and a tick's length: nothing after.
                assert!(
                    speech[0].len() <= (300 + 1600 + 100 + 20) * MS,
                    "{name}, {gap} ms after the words: read {} ms",
                    speech[0].len() / MS
                );
            }
        }
    }

    #[test]
    fn a_thump_as_long_as_a_word_but_not_voiced_is_not_read_with_the_last_words() {
        // An earbud's thump or a hard key press can last 100 ms or more at the level of speech; it
        // is not at a pitch, so it is not words, and what follows the last words is not read.
        for thump in [150, 300] {
            let mut seg = Phrases::default();
            run(
                &mut seg,
                &[room(300), voice(1600), room(300), blow(thump, 0.03)],
            );
            let speech = seg.speech();
            assert_eq!(speech.len(), 1, "{thump} ms thump");
            assert!(
                speech[0].len() <= (300 + 1600 + 100 + 20) * MS,
                "{thump} ms thump: read {} ms",
                speech[0].len() / MS
            );
        }
    }

    #[test]
    fn short_words_after_a_pause_are_still_talking() {
        let mut seg = Phrases::default();
        run(&mut seg, &[room(2000)]);
        assert_eq!(seg.quiet(), Duration::from_millis(2000));
        run(&mut seg, &[voice(900), room(500)]);
        assert_eq!(seg.sealed().len(), 1, "the pause sealed the phrase");
        // Words of 160 ms with 60 ms between: each run is too short to make words alone.
        for _ in 0..20 {
            run(&mut seg, &[voice(160), room(60)]);
            assert!(
                seg.quiet() <= Duration::from_millis(60),
                "{:?}",
                seg.quiet()
            );
        }
    }

    #[test]
    fn a_loud_laugh_before_quieter_dictation_does_not_end_the_yap() {
        let mut seg = Phrases::default();
        run(
            &mut seg,
            &[room(300), tone(600, 0.9), room(500), tone(5000, 0.04)],
        );
        assert!(
            seg.quiet() < Duration::from_millis(500),
            "{:?}",
            seg.quiet()
        );
    }

    #[test]
    fn a_deaf_chunk_is_kept_but_is_not_speech() {
        // The listening click comes just after the first sound: it must neither be a word nor
        // keep the yap from going quiet, yet no audio is dropped.
        let mut seg = Phrases::default();
        seg.push(&room(100), false);
        seg.push(&voice(300), true);
        assert!(seg.open().is_none());
        assert_eq!(seg.quiet(), Duration::from_millis(400));
        seg.push(&voice(500), false);
        assert!(seg.open().is_some_and(|p| p.len() >= 800 * MS));
    }

    /// Speech with a 40 ms dip each second, as real speech has (a steady tone would drown the floor).
    fn talk(seconds: usize) -> Vec<f32> {
        (0..seconds)
            .flat_map(|_| [voice(960), room(40)].concat())
            .collect()
    }

    #[test]
    fn a_long_sentence_with_only_40_ms_dips_is_cut_at_a_quiet_frame_before_8_s() {
        // No real pause (every dip is 2 frames): the fallback, the quietest frame, cuts it.
        let mut seg = Phrases::default();
        run(&mut seg, &[talk(10)]);
        assert_eq!(seg.sealed().len(), 1, "cut once, at the 8 s limit");
        let ms = seg.sealed()[0].len() / MS;
        assert!(
            (7000..=8040).contains(&ms),
            "cut after a dip in the last second: {ms} ms"
        );
        assert!(
            seg.open().is_some(),
            "the rest carries on as the next piece"
        );
    }

    #[test]
    fn a_long_sentence_is_cut_in_its_pause_not_in_a_word() {
        let mut seg = Phrases::default();
        // 6.8 s of talk, a 300 ms pause (too short to seal), then talk past the 8 s limit.
        run(
            &mut seg,
            &[room(300), talk(6), voice(500), room(300), talk(3)],
        );
        assert_eq!(seg.sealed().len(), 1, "cut once, at the 8 s limit");
        let ms = seg.sealed()[0].len() / MS;
        assert!(
            (6900..=7000).contains(&ms),
            "cut in the middle of the 300 ms pause: {ms} ms"
        );
    }

    #[test]
    fn the_longest_pause_wins_and_none_means_no_pause() {
        let f = |s: &str| -> Vec<(f32, bool, bool)> {
            s.chars().map(|c| (0.0, c == 's', false)).collect()
        };
        assert_eq!(longest_pause_middle(&f("ss..ss....s")), Some(8));
        assert_eq!(
            longest_pause_middle(&f("...ss...")),
            Some(6),
            "the latest on a tie"
        );
        assert_eq!(longest_pause_middle(&f("ssss")), None);
        // A dip of one or two frames (40 ms) inside a word is not a pause.
        assert_eq!(longest_pause_middle(&f("ss..ss.s..ss")), None);
    }

    #[test]
    fn a_breath_as_loud_and_long_as_a_word_is_not_words() {
        for amp in [0.003, 0.01, 0.03, 0.1] {
            let mut seg = Phrases::default();
            run(&mut seg, &[room(300), blow(600, amp), room(1000)]);
            assert!(
                seg.open().is_none(),
                "breath at {amp} is not read as a guess"
            );
            assert!(
                seg.speech().is_empty(),
                "breath at {amp} is not read as words"
            );
        }
    }

    #[test]
    fn a_faint_voice_is_typed_but_not_shown_and_a_clear_one_is_both() {
        // The middle rises, as speech does. A voice that is faint but for 200 ms of it is clear.
        for (level, rise, shown) in [(0.5, 100, 0), (0.5, 200, 1), (2.0, 200, 1)] {
            let words = [voice(700), tone(rise, 0.35), voice(900 - rise)].concat();
            let words = words.into_iter().zip(blow(1600, 0.02));
            let words = words.map(|(v, n)| level * v + n).collect();
            let audio = [blow(1000, 0.02), words, blow(1000, 0.02)];
            let (mut typed, mut seen) = (Phrases::default(), Phrases::shown());
            run(&mut typed, &audio);
            run(&mut seen, &audio);
            assert_eq!((typed.speech().len(), seen.speech().len()), (1, shown));
        }
    }

    #[test]
    fn a_song_that_goes_on_after_the_speaker_is_not_shown() {
        // The voice rises and falls as speech does. The song is 14 dB under it and rises by 8 dB.
        let rise = |ms, amp: f32| [tone(ms, amp), tone(200, 2.5 * amp), tone(ms, amp)].concat();
        let song = |ms: usize| rise(ms / 2 - 100, 0.02);
        let words = || rise(300, 0.1);
        let mut seen = Phrases::shown();
        run(
            &mut seen,
            &[song(1000), words(), song(1000), words(), song(3000)],
        );
        assert_eq!(seen.sealed().len(), 2, "both phrases of the voice");
        assert!(seen.open().is_none(), "the song");
    }

    #[test]
    fn a_phrase_far_quieter_than_the_loudest_is_shown() {
        let mut seen = Phrases::shown();
        let audio = [
            room(300),
            tone(900, 0.7),
            room(1000),
            tone(900, 0.1),
            room(1000),
        ];
        run(&mut seen, &audio);
        assert_eq!(seen.sealed().len(), 2);
    }

    /// How a yap is read, once it is seen that the parts and what is left are all of it, and that no part is next to no speech.
    fn ended(sound: &[Vec<f32>]) -> Spans {
        let mut seg = Phrases::default();
        run(&mut seg, sound);
        let spans = seg.ended();
        let mut from = 0;
        for part in &spans.parts {
            assert_eq!(part.start, from);
            assert!(part.len() <= PART_MOST);
            assert!(seg.talked(part.clone()) >= PART_LEAST);
            from = part.end;
        }
        assert_eq!(spans.rest, from);
        assert!(!spans.left().is_empty() || seg.sounded <= from);
        spans
    }

    #[test]
    fn a_part_ends_in_the_first_pause_of_half_a_second_after_20_s() {
        let talk = |ms: usize| [voice(ms), room(700), voice(ms), room(300)].concat();
        // Pauses of 0.7 s at 3, 10.2, 17.4, 24.6, 31.8, 39 and 46.2 s, and shorter ones between.
        let both = [talk(2600), talk(3600)].concat();
        let yap = [room(400), both.clone(), both.clone(), both, talk(2600)];
        let parts = ended(&yap).parts;
        let ends: Vec<usize> = parts.iter().map(|part| part.end / MS).collect();
        assert_eq!(ends.len(), 2, "{ends:?}");
        assert!((24_600..25_300).contains(&ends[0]), "{ends:?}");
        assert!((46_200..46_900).contains(&ends[1]), "{ends:?}");
    }

    #[test]
    fn a_part_is_never_too_long_and_none_ends_after_a_very_long_quiet() {
        let quiet = |seconds: usize| room(seconds * 1000);
        assert_eq!(ended(&[room(300), talk(80), quiet(1)]).parts.len(), 2);
        // Somebody thinks for a long time before the first word, in the middle, and at the end.
        let yap = [quiet(80), voice(3000), quiet(80), voice(3000), quiet(80)];
        assert!(ended(&yap).parts.is_empty());
        let said = [room(300), talk(11)].concat();
        let yap = [said.clone(), quiet(25), voice(3000), room(400)];
        assert_eq!(ended(&yap).parts.len(), 1);
        // Too long for one piece with the phrase behind it: the phrases before it take their share.
        let yap = [said, quiet(40), voice(3000), room(400)];
        assert!(ended(&yap).parts.is_empty());
    }

    #[test]
    fn a_word_after_20_s_of_thinking_is_read_with_what_follows() {
        let word = [room(20_000), voice(300), room(900)].concat();
        let spans = ended(&[word, voice(6000), room(900), voice(4000), room(400)]);
        assert_eq!(spans.parts.len(), 1);
        assert!(spans.rest > 27_200 * MS, "{} ms", spans.rest / MS);
    }

    #[test]
    fn noise_before_a_word_is_no_talking_though_it_is_in_the_phrase() {
        let word = [clicks(3000), voice(700)].concat();
        let said = [room(300), talk(18)].concat();
        assert!(ended(&[said, word, room(400)]).parts.is_empty());
        let word = [room(300), clicks(20_000), voice(700), room(900)].concat();
        let spans = ended(&[word, voice(6000), room(900), voice(4000), room(400)]);
        assert_eq!(spans.parts.len(), 1);
        assert!(spans.rest > 27_900 * MS, "{} ms", spans.rest / MS);
    }

    #[test]
    fn next_to_no_speech_after_the_last_cut_is_read_with_the_part_before() {
        let said = [room(300), talk(18), room(2000)].concat();
        for (last, count) in [
            (room(3000), 1),
            (tone(140, 0.002), 0),
            (tone(140, 0.009), 0),
            (voice(300), 0),
            (voice(4000), 1),
        ] {
            let spans = ended(&[said.clone(), last, room(400)]);
            assert_eq!(spans.parts.len(), count);
        }
    }

    #[test]
    fn the_open_piece_in_a_pause_is_the_sound_that_is_sealed() {
        let mut seg = Phrases::shown();
        run(&mut seg, &[room(300), voice(900), room(200)]);
        let open = seg.open().unwrap();
        assert!(seg.paused());
        run(&mut seg, &[room(900)]);
        assert_eq!(seg.sealed(), [open]);
    }

    #[test]
    fn a_shown_phrase_ends_after_the_pause_the_app_names() {
        for (pause, count) in [(500, 1), (700, 0)] {
            let mut seg = Phrases::shown_after(Duration::from_millis(pause));
            run(&mut seg, &[room(300), voice(900), room(600)]);
            assert_eq!(seg.sealed().len(), count, "{pause}");
        }
    }

    #[test]
    fn a_voice_less_than_12_db_over_a_steady_noise_is_words_and_the_noise_alone_is_not() {
        let fan = |ms| blow(ms, 0.02);
        let mut seg = Phrases::default();
        let words = voice(2000)
            .into_iter()
            .zip(fan(2000))
            .map(|(v, n)| 0.6 * v + n);
        run(&mut seg, &[fan(1000), words.collect(), fan(300)]);
        assert!(seg.open().is_some_and(|p| p.len() >= 2000 * MS));
        assert!(
            seg.quiet() <= Duration::from_millis(320),
            "{:?}",
            seg.quiet()
        );

        let mut seg = Phrases::default();
        run(&mut seg, &[fan(6000)]);
        assert!(seg.quiet() >= Duration::from_millis(5900));
        assert!(seg.speech().is_empty());
    }

    #[test]
    fn a_voice_in_noise_is_still_words() {
        let noisy: Vec<f32> = voice(500)
            .iter()
            .zip(blow(500, 0.01))
            .map(|(v, n)| v + n)
            .collect();
        let mut seg = Phrases::default();
        run(&mut seg, &[room(300), noisy, room(1000)]);
        assert_eq!(seg.speech().len(), 1);
    }
}
