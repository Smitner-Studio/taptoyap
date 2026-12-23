//! How the line of words moves: one calm stream. It flows left at the speed of the speech, and what changes
//! gently is that speed, so no word starts it anew. Above all, the newest word stands fully in sight in the
//! frame that brings it: the stream keeps a part of the room free behind the last word, and should that not
//! do, the line jumps. It never goes back. Nothing here draws or measures (`card.rs` does), so it is tested
//! without a window. Its numbers are with the rest of the feel (`feel.rs`); `stream.json` holds what must
//! come out.
//!
//! Places are pixels from where the yap's first word began; `x` is where that beginning stands in the room.

use super::feel::{BRAKE, EASE, EDGE, HURRY, KEEP, MARGIN, MEAN, PULL, WORD_OUT};
use super::line::{Piece, SPACE};

/// The longest step of the stream, in seconds.
const STEP: f64 = 1.0 / 240.0;
/// Slower than this many pixels a second is standing, and a way shorter than this is not drawn anew.
const STILL: f64 = 0.3;
const SEEN: f64 = 0.1;

/// A word and the room it takes.
#[derive(Clone, Debug)]
pub struct Measured {
    pub piece: Piece,
    pub width: f32,
    /// Where each of its characters begins, and the last one ends.
    pub stops: Vec<f32>,
}

/// A word in its place. One that was taken back fades there for `age` seconds.
struct Placed {
    word: Measured,
    at: f64,
    age: f32,
}

impl Placed {
    fn end(&self) -> f64 {
        self.at + f64::from(self.word.width)
    }
}

/// A word to draw, from the left edge of the room.
pub struct Drawn<'a> {
    pub word: &'a Measured,
    pub left: f32,
    pub opacity: f32,
}

#[derive(Default)]
pub struct Slide {
    /// The words on the line, the first of them the yap's `first`th.
    words: Vec<Placed>,
    first: usize,
    gone: Vec<Placed>,
    room: f64,
    /// The part of the room that stays free.
    free: f64,
    x: f64,
    /// Where it was last said to have moved.
    drawn: f64,
    speed: f64,
    /// The speed of the speech, in pixels a second.
    talk: f64,
    /// Where the last word ends, and the farthest it ever did.
    end: f64,
    top: f64,
    /// The person asked for less motion; the yap is over.
    calm: bool,
    over: bool,
}

impl Slide {
    /// The line is `room` pixels wide, of which the part `free` stays free.
    pub fn aim(&mut self, room: f32, free: f64, calm: bool) {
        let room = f64::from(room);
        let other = self.room != 0.0 && self.room != room;
        (self.room, self.free, self.calm) = (room, free, calm);
        if other {
            // Another style of card is another line: it does not flow there.
            (self.x, self.speed, self.talk) = (self.rest(), 0.0, 0.0);
        }
    }

    /// The yap's words from the `from`th on.
    pub fn lay(&mut self, from: usize, mut new: Vec<Measured>) {
        if from + new.len() <= self.first {
            // All that is on the line was taken back.
            self.words.clear();
            self.first = from;
        }
        // What went out at the left is out for good.
        new.drain(..self.first.saturating_sub(from));
        let from = from.max(self.first);
        self.first = self.first.max(from.saturating_sub(self.words.len()));

        let mut old = self.words.split_off(from - self.first);
        let same = |(a, b): &(&Placed, &Measured)| a.word.piece.text == b.piece.text;
        let head = old.iter().zip(&new).take_while(same).count();
        let tail = old[head..].iter().rev().zip(new[head..].iter().rev());
        let tail = tail.take_while(same).count();
        let behind = new.len() - tail;
        let mut kept = old.split_off(old.len() - tail).into_iter();
        let mut old = old.into_iter();
        let mut next = self.words.last().map(|word| word.end() + f64::from(SPACE));
        for (i, word) in new.into_iter().enumerate() {
            let was = if i < behind { old.next() } else { kept.next() };
            // Words that change follow each other; those before and behind them keep their places, but for
            // one that a longer word pushes on.
            let was = was.filter(|_| i <= head || i >= behind).map(|was| was.at);
            let at = match (was, next) {
                (Some(was), next) => was.max(next.unwrap_or(was)),
                (None, next) => next.unwrap_or(0.0),
            };
            let word = Placed { word, at, age: 0.0 };
            next = Some(word.end() + f64::from(SPACE));
            self.words.push(word);
        }
        self.gone.extend(old);
        self.find_last();
        let words = &self.words;
        self.gone.retain(|gone| {
            words
                .iter()
                .all(|w| w.end() <= gone.at || gone.end() <= w.at)
        });
        let end = self.words.last().map_or(self.end, Placed::end);
        self.ends(end);
    }

    /// So much was taken back that the last word is out at the left: the line does not go back for it, the
    /// words that are left get new places.
    fn find_last(&mut self) {
        let edge = self.room * (1.0 - self.free);
        let Some(last) = self.words.last() else {
            return;
        };
        if last.at + self.x < 0.0 && last.end() < self.end {
            let on = (edge - self.x - last.end()).max(0.0);
            self.words.iter_mut().for_each(|word| word.at += on);
        }
    }

    /// The last word ends there. Only what goes beyond the farthest end so far is new speech: a guess that is
    /// taken back and made again is not said twice.
    fn ends(&mut self, end: f64) {
        let edge = self.room * (1.0 - self.free);
        self.talk += (end - self.top.max(edge)).max(0.0) / MEAN;
        self.top = self.top.max(end);
        self.end = end;
        let most = (self.room - MARGIN - end).min(0.0);
        if self.calm && self.x > most {
            // Half the room at once, but no further than the last word's beginning.
            let last = self.words.last().map_or(0.0, |word| word.at);
            self.x = (self.x - self.room / 2.0).max(-last);
        }
        self.x = self.x.min(most);
    }

    /// Where it stands when nobody speaks.
    fn rest(&self) -> f64 {
        (self.room * (1.0 - self.free) - self.end).min(0.0)
    }

    /// The speed it should have now.
    fn want(&self) -> f64 {
        let lag = self.x - self.rest();
        let left = (self.room - self.end - self.x) / (self.room * self.free / 2.0);
        let hurry = 1.0 + HURRY * (1.0 - left).clamp(0.0, 1.0);
        let want = self.talk * (1.0 + lag / BRAKE).clamp(0.0, 1.0) + PULL * lag * hurry;
        let last = self.words.last();
        let most = last.map_or(f64::INFINITY, |w| KEEP * (w.at + self.x - f64::from(EDGE)));
        want.min(most).max(0.0)
    }

    fn go(&mut self, seconds: f64) {
        // A frame is cut into equal steps with nothing left over: carried on, the rest would make one frame
        // go farther than the next at the same speed.
        let steps = (seconds / STEP - 1e-3).ceil().max(1.0);
        let step = seconds / steps;
        let least = self.words.last().map_or(f64::NEG_INFINITY, |word| -word.at);
        for _ in 0..steps as usize {
            self.talk *= (-step / MEAN).exp();
            self.speed += (self.want() - self.speed) * step / EASE;
            self.x = (self.x - self.speed * step).max(least.min(self.x));
        }
    }

    fn flows(&self) -> bool {
        // Without a room yet there is no speed to be had: `want` divides by it.
        self.room > 0.0 && !self.calm && !self.over && (self.speed > STILL || self.want() > STILL)
    }

    /// The yap is over: everything stands.
    pub fn land(&mut self) {
        self.over = true;
        self.gone.clear();
    }

    pub fn moves(&self) -> bool {
        self.flows() || !self.gone.is_empty()
    }

    /// Move on by `dt` seconds. True when it looks different.
    pub fn step(&mut self, dt: f32) -> bool {
        let fades = !self.gone.is_empty();
        self.gone.retain_mut(|word| {
            word.age += dt;
            word.age < WORD_OUT
        });
        if self.flows() {
            self.go(f64::from(dt));
        }
        let x = self.x;
        let out = self.words.iter().take_while(|w| w.end() + x <= 0.0).count();
        self.words.drain(..out);
        self.first += out;
        let moved = (x - self.drawn).abs() >= SEEN;
        if moved {
            self.drawn = x;
        }
        fades || moved
    }

    /// The words of which something can be seen.
    pub fn drawn(&self) -> impl Iterator<Item = Drawn<'_>> {
        self.gone
            .iter()
            .chain(&self.words)
            .map(|word| Drawn {
                word: &word.word,
                left: (word.at + self.x) as f32,
                opacity: 1.0 - word.age / WORD_OUT,
            })
            .filter(|word| word.left + word.word.width > 0.0 && word.left < self.room as f32)
    }

    /// How much of the colour is left `x` pixels from the left edge: all of it, until something has gone
    /// out there.
    pub fn edge(&self, x: f32) -> f32 {
        let wide = EDGE.min(-2.0 * self.x as f32);
        if x < wide { (x / wide).max(0.0) } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: f32 = 200.0;
    const DT: f32 = 0.016;

    /// Words of 10 pixels a letter.
    fn measured(text: &str) -> Vec<Measured> {
        let word = |text: &str| Measured {
            piece: Piece {
                text: text.into(),
                look: Default::default(),
                newest: false,
            },
            width: 10.0 * text.len() as f32,
            stops: (0..=text.len()).map(|i| 10.0 * i as f32).collect(),
        };
        text.split_whitespace().map(word).collect()
    }

    /// A line of 200 pixels, half of it free.
    fn line(calm: bool) -> Slide {
        let mut slide = Slide::default();
        slide.aim(ROOM, 0.5, calm);
        slide
    }

    fn rest(slide: &mut Slide) {
        for _ in 0..1000 {
            slide.step(DT);
        }
        assert!(!slide.moves() && !slide.step(DT), "at rest nothing moves");
    }

    /// Each word that can be seen, and its left edge.
    fn seen(slide: &Slide) -> Vec<(&str, f32)> {
        slide
            .drawn()
            .map(|d| (d.word.piece.text.as_str(), d.left))
            .collect()
    }

    #[test]
    fn it_flows_as_the_table_says_in_three_rooms() {
        #[derive(serde::Deserialize)]
        struct Table {
            /// Seconds, and where the last word ends.
            events: Vec<Vec<f64>>,
            /// `out` holds every so many sixtieths of a second.
            every: usize,
            rooms: Vec<Room>,
        }
        #[derive(serde::Deserialize)]
        struct Room {
            room: f32,
            free: f64,
            out: Vec<f64>,
        }
        let table: Table = serde_json::from_str(include_str!("stream.json")).unwrap();
        for Room { room, free, out } in table.rooms {
            let mut s = Slide::default();
            s.aim(room, free, false);
            let mut events = table.events.iter().peekable();
            for frame in 1..=out.len() * table.every {
                let now = frame as f64 / 60.0 + 1e-9;
                while let Some(event) = events.next_if(|event| event[0] <= now) {
                    s.ends(event[1]);
                }
                if s.flows() {
                    s.go(1.0 / 60.0);
                }
                if frame % table.every == 0 {
                    let want = out[frame / table.every - 1];
                    let off = (s.x - want).abs();
                    assert!(off <= 0.01, "{room}, frame {frame}: {} {want}", s.x);
                }
            }
        }
    }

    /// Look at the line in each frame of many updates, in the room of each style: new words, corrections that
    /// make it longer or shorter, words put in and taken out, after few frames and after many.
    fn updates(mut look: impl FnMut(&Slide, &str)) {
        let letters = [3, 7, 2, 5, 9, 4, 1, 6, 11, 3, 5, 8, 2, 4];
        for (room, free, calm) in [(274.0, 0.4, false), (187.0, 0.5, false), (274.0, 0.4, true)] {
            for frames in [0, 1, 3, 18, 200] {
                let (mut s, mut all) = (Slide::default(), Vec::<String>::new());
                s.aim(room, free, calm);
                look(&s, "a new line");
                let mut give = |all: &[String], what: &str| {
                    let from = all.len().saturating_sub(24);
                    s.lay(from, measured(&all[from..].join(" ")));
                    look(&s, what);
                    for _ in 0..frames {
                        s.step(DT);
                        look(&s, what);
                    }
                };
                for (i, at_once) in [2, 3, 2, 1, 3, 3, 2, 3, 5, 2, 3, 1].into_iter().enumerate() {
                    for _ in 0..at_once {
                        let n = all.len();
                        all.push("abcdefghijk"[..letters[n % letters.len()]].into());
                    }
                    give(&all, "new words");
                    let n = all.len();
                    all[n - 2] = "longer-than-it".into();
                    give(&all, "a longer word before the last");
                    all[n - 1] = "x".repeat(4 + i);
                    give(&all, "another last word");
                    all[n - 2] = "y".into();
                    give(&all, "a shorter word before the last");
                    all.insert(n - 1, "put-in".into());
                    give(&all, "a word put in");
                    all.push("new".into());
                    give(&all, "a new word while the line flows");
                    all.remove(n - 1);
                    give(&all, "a word taken out");
                }
                all.push("w".repeat(40));
                give(&all, "a word wider than the room");
                all.push("so".into());
                give(&all, "the word after it");
                all.truncate(5);
                give(&all, "nearly all taken back");
                all.push("again".into());
                give(&all, "and a new word");
            }
        }
    }

    #[test]
    fn the_newest_word_is_in_the_room_in_its_first_frame_and_in_every_other() {
        updates(|s, what| {
            let Some(last) = s.words.last() else { return };
            let drawn = s.drawn().last().expect("the last word is in sight");
            assert_eq!(drawn.word.piece.text, last.word.piece.text, "{what}");
            let end = drawn.left + drawn.word.width;
            assert!(end <= s.room as f32, "{what}: {end} of {}", s.room);
            let fits = f64::from(drawn.word.width) <= s.room - MARGIN;
            assert!(drawn.left > -0.01 || !fits, "{what}: {}", drawn.left);
        });
    }

    #[test]
    fn a_line_without_a_room_yet_stands_and_shows_its_first_word_once_it_has_one() {
        let mut s = Slide::default();
        assert!(!s.moves() && !s.step(DT));
        s.aim(ROOM, 0.5, false);
        s.lay(0, measured("aaa"));
        assert_eq!(seen(&s), [("aaa", 0.0)]);
    }

    #[test]
    fn words_never_lie_on_each_other() {
        updates(|s, what| {
            let mut words: Vec<_> = s.drawn().map(|d| (d.left, d.word.width)).collect();
            words.sort_by(|a, b| a.0.total_cmp(&b.0));
            for two in words.windows(2) {
                let over = two[0].0 + two[0].1 - two[1].0;
                assert!(over < 0.01, "{what}: {two:?}");
            }
        });
    }

    #[test]
    fn the_line_never_goes_back() {
        let mut before = 0.0;
        updates(|s, what| {
            assert!(s.x <= before || what == "a new line", "{what}");
            before = s.x;
        });
    }

    #[test]
    fn a_short_line_stands_and_a_word_does_not_start_the_stream_with_a_jerk() {
        let mut s = line(false);
        s.lay(0, measured("aaa bbb"));
        assert_eq!(seen(&s), [("aaa", 0.0), ("bbb", 34.0)]);
        assert!(!s.moves(), "it has not reached the free place");
        s.lay(0, measured("aaa bbb cccccc"));
        assert_eq!(seen(&s)[2], ("cccccc", 68.0), "it stands there at once");
        let (mut x, mut speed) = (0.0, 0.0);
        while s.moves() {
            s.step(DT);
            let now = x - s.x;
            assert!(now >= 0.0 && now - speed < 0.1, "{now} after {speed}");
            (x, speed) = (s.x, now);
        }
        assert!(s.x < -10.0);
        rest(&mut s);
    }

    #[test]
    fn a_corrected_word_changes_its_letters_and_nothing_else_moves_unless_it_must() {
        let mut s = line(false);
        s.lay(0, measured("a bbb c"));
        s.lay(0, measured("a dd c"));
        assert_eq!(seen(&s), [("a", 0.0), ("dd", 14.0), ("c", 48.0)]);
        s.lay(0, measured("a eeee c"));
        assert_eq!(seen(&s), [("a", 0.0), ("eeee", 14.0), ("c", 58.0)]);
        assert!(!s.moves(), "the old form does not fade");
        s.lay(0, measured("a"));
        assert_eq!(seen(&s).len(), 3, "what is taken back does");
        rest(&mut s);
        assert_eq!(seen(&s), [("a", 0.0)]);
    }

    #[test]
    fn many_words_at_once_follow_what_is_there_and_what_is_out_is_dropped() {
        let mut s = line(false);
        s.lay(0, measured("aaa bbb"));
        s.lay(30, measured("ccc ddd eee fff"));
        assert_eq!(seen(&s).last(), Some(&("fff", 166.0)), "it jumped");
        rest(&mut s);
        assert_eq!(s.first + s.words.len(), 34);
        assert!(s.words.len() < 6);
    }

    #[test]
    fn after_a_yap_of_25_minutes_the_line_still_comes_to_rest() {
        let mut s = line(false);
        let words = measured(&"abcde ".repeat(24));
        for n in 0..3750 {
            s.lay(n, words.clone());
            s.step(DT);
        }
        assert!(s.end > 200_000.0);
        rest(&mut s);
    }

    #[test]
    fn at_the_end_of_the_yap_everything_stands_at_once() {
        let mut s = line(false);
        s.lay(0, measured("aaaaa bbbbb ccccc"));
        s.step(DT);
        s.lay(0, measured("aaaaa bbbbb"));
        assert!(s.moves());
        s.land();
        let stands = s.x;
        assert!(!s.moves() && !s.step(DT) && s.x == stands);
    }

    #[test]
    fn with_less_motion_the_line_moves_once_by_half_its_room() {
        let mut s = line(true);
        s.lay(0, measured("aaaaa bbbbb ccccc"));
        assert_eq!((s.x, s.moves()), (0.0, false), "there is room");
        s.lay(0, measured("aaaaa bbbbb ccccc ddddd"));
        assert_eq!((s.x, s.moves()), (-100.0, false));
    }

    #[test]
    fn the_fade_at_the_left_grows_with_the_way() {
        let mut s = line(false);
        assert_eq!(s.edge(0.0), 1.0, "nothing has gone out");
        for (x, wide) in [(-5.0, 10.0), (-100.0, EDGE)] {
            s.x = x;
            let edge = [0.0, wide / 2.0, wide].map(|x| s.edge(x));
            assert_eq!(edge, [0.0, 0.5, 1.0]);
        }
    }
}
