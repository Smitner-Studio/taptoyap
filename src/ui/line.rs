//! The pop-up card's line of words: what is on it, how each word is drawn and which of them fit.
//! Three treatments, and no more: the newest words are dimmer and settle to full when the next
//! arrive; a word said loudly is bold; a word the model was unsure of has a dotted underline. No
//! colour, no size. Nothing here draws (`card.rs` does), so the rules are tested without a window.
//!
//! A word's look is fixed when it lands, and every word is given room for its bold form, so
//! nothing ever changes the width of the line or moves a word on it.

use crate::transcribe::{Look, Word, looks};

/// The gap between two words, which the width of a line is measured with as well.
pub const SPACE: f32 = 4.0;
/// Only this many of the newest words are laid out: a yap can run on for minutes.
pub const TAIL: usize = 24;

/// A word on the line: its text, how it was said, and whether it is among the newest.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub look: Look,
    pub newest: bool,
}

/// The words of the yap so far: the finished ones, and the guess for what is being said.
#[derive(Default)]
pub struct Line {
    heard: Vec<Word>,
    landed: Vec<Look>,
    guess: Vec<Word>,
    guessed: Vec<Look>,
    /// The words from here on are the newest: the ones the latest change of text brought.
    fresh_from: usize,
}

impl Line {
    pub fn clear(&mut self) {
        *self = Line::default();
    }

    /// Take the preview: `sure` words finish, `tentative` replaces the guess. True when the
    /// words changed (new finished words, or a guess that reads differently).
    pub fn take(&mut self, sure: &[Word], tentative: &[Word]) -> bool {
        let before = self.texts();
        let changed = !sure.is_empty() || !same_words(tentative, &self.guess);
        let fresh = looks(&self.heard, sure);
        for (i, look) in fresh.into_iter().enumerate() {
            // The guess already showed this word, so it keeps the look it had there.
            let shown = self.guess.get(i).filter(|g| g.text == sure[i].text);
            self.landed.push(shown.map_or(look, |_| self.guessed[i]));
        }
        self.heard.extend(sure.iter().cloned());
        self.guess = tentative.to_vec();
        self.guessed = looks(&self.heard, &self.guess);
        let after = self.texts();
        if before != after {
            let common = before
                .iter()
                .zip(&after)
                .take_while(|(a, b)| a == b)
                .count();
            self.fresh_from = common.min(after.len());
        }
        changed
    }

    /// The yap is over: nothing newer will arrive to settle the newest words, so they settle now.
    /// True when some were still dim.
    pub fn settle(&mut self) -> bool {
        let dim = self.fresh_from < self.heard.len() + self.guess.len();
        self.fresh_from = usize::MAX;
        dim
    }

    fn texts(&self) -> Vec<String> {
        let all = self.heard.iter().chain(&self.guess);
        all.map(|w| w.text.clone()).collect()
    }

    /// The newest `TAIL` words, and whether there were more before them.
    pub fn pieces(&self) -> (Vec<Piece>, bool) {
        let all = self.heard.iter().zip(&self.landed);
        let all = all.chain(self.guess.iter().zip(&self.guessed));
        let from = (self.heard.len() + self.guess.len()).saturating_sub(TAIL);
        let pieces = all
            .enumerate()
            .skip(from)
            .map(|(i, (w, look))| Piece {
                text: w.text.clone(),
                look: *look,
                newest: i >= self.fresh_from,
            })
            .collect();
        (pieces, from > 0)
    }

    /// The words as plain text.
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.texts().join(" ")
    }
}

fn same_words(a: &[Word], b: &[Word]) -> bool {
    a.iter().map(|w| &w.text).eq(b.iter().map(|w| &w.text))
}

/// The room a word takes: wide enough for its bold form, so a word turning bold moves nothing.
pub fn slot(regular: f32, bold: f32) -> f32 {
    regular.max(bold)
}

/// Where a line `room` pixels wide starts, of words that take `widths`: the first of them with
/// all that follows fits, behind an ellipsis of `ellipsis` pixels if any word is cut off (or if
/// `hidden_before`, words fell off the front already). Always at least the last word.
pub fn fit_from(widths: &[f32], ellipsis: f32, room: f32, hidden_before: bool) -> (usize, bool) {
    for start in 0..widths.len() {
        let elided = hidden_before || start > 0;
        let words = widths[start..].iter().sum::<f32>();
        let gaps = SPACE * (widths.len() - start - 1) as f32;
        let dots = if elided { ellipsis + SPACE } else { 0.0 };
        if words + gaps + dots <= room {
            return (start, elided);
        }
    }
    (widths.len().saturating_sub(1), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Vec<Word> {
        text.split_whitespace().map(Word::plain).collect()
    }

    fn heard(text: &str, level: f32, confidence: Option<f32>) -> Word {
        Word {
            level: Some(level),
            confidence,
            ..Word::plain(text)
        }
    }

    fn newest(line: &Line) -> Vec<String> {
        let (pieces, _) = line.pieces();
        pieces
            .into_iter()
            .filter(|p| p.newest)
            .map(|p| p.text)
            .collect()
    }

    #[test]
    fn the_newest_words_are_dim_and_settle_to_full_when_the_next_arrive() {
        let mut line = Line::default();
        line.take(&[], &plain("Hello wor"));
        assert_eq!(
            newest(&line),
            ["Hello", "wor"],
            "everything is new at first"
        );
        line.take(&[], &plain("Hello world how"));
        assert_eq!(newest(&line), ["world", "how"], "Hello settled");
        // The same words again change nothing: nothing settles on its own.
        assert!(!line.take(&[], &plain("Hello world how")));
        assert_eq!(newest(&line), ["world", "how"]);
        // The guess becomes a finished phrase of the same words: still the same two.
        line.take(&plain("Hello world how"), &[]);
        assert_eq!(newest(&line), ["world", "how"]);
        line.take(&[], &plain("are"));
        assert_eq!(
            newest(&line),
            ["are"],
            "the next words arrive and the rest settle"
        );
    }

    #[test]
    fn when_the_yap_ends_every_word_settles_to_full() {
        let mut line = Line::default();
        line.take(&[], &plain("the other one"));
        assert_eq!(newest(&line), ["the", "other", "one"]);
        assert!(line.settle(), "something was dim");
        assert!(newest(&line).is_empty());
        assert!(!line.settle(), "nothing left to settle");
        // A yap that ends in finished words settles the same.
        line.clear();
        line.take(&plain("so then"), &[]);
        assert!(line.settle());
        assert!(newest(&line).is_empty());
    }

    #[test]
    fn a_revised_word_is_new_again_and_a_new_yap_starts_empty() {
        let mut line = Line::default();
        line.take(&[], &plain("one two thre"));
        line.take(&[], &plain("one two three"));
        assert_eq!(newest(&line), ["three"]);
        line.clear();
        assert_eq!(line.text(), "");
        assert!(line.pieces().0.is_empty());
    }

    #[test]
    fn a_loud_word_is_bold_an_unsure_one_marked_and_the_look_is_kept_when_the_guess_lands() {
        let mut line = Line::default();
        let said = vec![
            heard("so", -30.0, None),
            heard("I", -30.0, Some(0.9)),
            heard("said", -30.0, Some(0.2)),
            heard("no", -30.0, None),
            heard("WAY", -22.0, Some(0.9)),
        ];
        line.take(&[], &said);
        let looks = |l: &Line| {
            l.pieces()
                .0
                .iter()
                .map(|p| (p.look.bold, p.look.unsure))
                .collect::<Vec<_>>()
        };
        let guessed = looks(&line);
        assert_eq!(
            guessed,
            [
                (false, false),
                (false, false),
                (false, true),
                (false, false),
                (true, false)
            ]
        );
        // The phrase lands, and a much louder run of words after it moves the median: no restyling.
        line.take(&said, &[]);
        assert_eq!(looks(&line), guessed);
        let louder: Vec<Word> = (0..8).map(|_| heard("x", -12.0, None)).collect();
        line.take(&louder, &[]);
        assert_eq!(looks(&line)[..5], guessed[..]);
    }

    #[test]
    fn only_the_newest_words_are_laid_out() {
        let mut line = Line::default();
        let long: String = (0..40).map(|i| format!("w{i} ")).collect();
        line.take(&plain(&long), &[]);
        let (pieces, hidden) = line.pieces();
        assert_eq!((pieces.len(), hidden), (TAIL, true));
        assert_eq!(pieces.last().unwrap().text, "w39");
    }

    #[test]
    fn a_word_keeps_its_room_whether_or_not_it_is_bold() {
        // Bold is wider than regular, and the slot is the wider: the same either way.
        assert_eq!(slot(30.0, 33.0), 33.0);
        assert_eq!(slot(34.0, 33.0), 34.0);
    }

    #[test]
    fn the_line_starts_at_the_first_word_from_which_all_the_rest_fits_behind_an_ellipsis() {
        let widths = [30.0, 30.0, 30.0, 30.0];
        // Three gaps of SPACE: 4 * 30 + 12 = 132.
        assert_eq!(fit_from(&widths, 8.0, 132.0, false), (0, false));
        // One word short: the first goes, an ellipsis stands in: 8 + 4 + 3 * 30 + 8 = 110.
        assert_eq!(fit_from(&widths, 8.0, 131.0, false), (1, true));
        assert_eq!(fit_from(&widths, 8.0, 110.0, false), (1, true));
        assert_eq!(fit_from(&widths, 8.0, 109.0, false), (2, true));
        // Words already off the front always need the ellipsis.
        assert_eq!(fit_from(&widths, 8.0, 132.0, true), (1, true));
        // Never fewer than the last word.
        assert_eq!(fit_from(&widths, 8.0, 5.0, false), (3, true));
    }
}
