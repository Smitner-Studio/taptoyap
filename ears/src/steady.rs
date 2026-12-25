//! What stands on the pop-up's line stays. A guess every 0.3 s reads the phrase anew, its last word is
//! often half heard ("un-", "insane" for "insatiable"), and a model wavers: "Latter-day", "Latter day",
//! and back. So a last word waits until a second guess has heard it or the words pause, and a correction
//! further left than the newest two waits for the finished phrase.

use crate::Word;

/// The newest words, which a new guess may still change.
const LOOSE: usize = 2;

/// One phrase while it is said: the words of its last guess, and those shown for it.
#[derive(Default)]
pub struct Line {
    last: Vec<Word>,
    shown: Vec<Word>,
}

impl Line {
    /// The words to show after the guess `new`; for `paused` see `steady`.
    pub fn guess(&mut self, new: &[Word], paused: bool) -> &[Word] {
        self.shown = steady(&self.shown, &self.last, new, paused);
        self.last = new.to_vec();
        &self.shown
    }

    pub fn shown(&self) -> &[Word] {
        &self.shown
    }
}

/// The words to show for the guess `new`, where those of `shown` stand for the same phrase and `last` is
/// the guess before. `paused`: nothing is being said at the end of `new`, or no second guess comes soon.
fn steady(shown: &[Word], last: &[Word], new: &[Word], paused: bool) -> Vec<Word> {
    let same = |a: &Word, b: &Word| plain(a) == plain(b);
    let again = |w: &Word| last.iter().rev().take(LOOSE).any(|l| same(l, w));
    let new = match new.split_last() {
        Some((word, before)) if !paused && !runs_on(word) && !again(word) => before,
        _ => new,
    };
    let (kept, loose) = shown.split_at(shown.len().saturating_sub(LOOSE));
    let rest = &new[place(kept, new)..];
    // A guess that hears less, or two words as one, takes nothing away; but the one word is not put beside the two.
    let first = rest.first();
    let as_one: String = loose.iter().map(plain).collect();
    let loose: &[Word] = if first.is_some_and(|f| plain(f) == as_one) {
        &[]
    } else {
        loose
    };
    let at = loose.iter().position(|w| first.is_some_and(|f| same(f, w)));
    let (before, loose) = loose.split_at(at.unwrap_or(0));
    let stay = &loose[place(rest, loose)..];
    [kept, before, rest, stay].concat()
}

/// Whether the word is in a script that writes no spaces (Thai, Lao, Burmese, Khmer, Chinese, Japanese): the whole
/// phrase is then one word, which would wait until a pause.
fn runs_on(w: &Word) -> bool {
    let spaceless = |c: char| matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{2e80}'..='\u{a4cf}');
    w.text.chars().any(spaceless)
}

fn plain(w: &Word) -> String {
    let letters = w.text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// How many words of `new` stand for `kept`: as many as take the fewest changes to become them, more on a tie.
fn place(kept: &[Word], new: &[Word]) -> usize {
    let new: Vec<String> = new.iter().map(plain).collect();
    let mut costs: Vec<usize> = (0..=new.len()).collect();
    for (i, word) in kept.iter().map(plain).enumerate() {
        let mut next = vec![i + 1];
        for (j, other) in new.iter().enumerate() {
            let same = costs[j] + usize::from(word != *other);
            next.push(same.min(costs[j + 1] + 1).min(next[j] + 1));
        }
        costs = next;
    }
    (0..costs.len())
        .rev()
        .min_by_key(|&j| costs[j])
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<Word> {
        text.split_whitespace().map(Word::plain).collect()
    }

    #[test]
    fn only_the_newest_two_words_change_and_what_follows_them_is_added() {
        for (shown, new, line) in [
            ("", "I am a", "I am a"),
            ("I am a ver", "I am a very nice", "I am a very nice"),
            // One word that becomes two further left, and two that become one.
            (
                "the Latter-day Saints call it",
                "the Latter day Saints call it celestial",
                "the Latter-day Saints call it celestial",
            ),
            (
                "the Latter day Saints call it",
                "the Latter-day Saints call it celestial",
                "the Latter day Saints call it celestial",
            ),
            (
                "in an actual here",
                "and an actual hereafter in",
                "in an actual hereafter in",
            ),
            // The newest two become one.
            (
                "of the Indo European mythology.",
                "of the Indo-European mythology.",
                "of the Indo European mythology.",
            ),
            (
                "the Indo European",
                "the Indo-European",
                "the Indo-European",
            ),
            // A guess that hears less takes nothing away.
            ("one two three four", "one two three", "one two three four"),
            ("one two three four", "", "one two three four"),
        ] {
            let line = words(line);
            assert_eq!(steady(&words(shown), &[], &words(new), true), line, "{new}");
        }
    }

    #[test]
    fn a_phrase_without_spaces_does_not_wait() {
        let mut shown = Vec::new();
        for new in ["今日は", "今日は天気が", "今日は天気がいいです"] {
            shown = steady(&shown, &words("今日は"), &words(new), false);
            assert_eq!(shown, words(new));
        }
    }

    #[test]
    fn a_last_word_waits_for_a_second_guess_or_a_pause() {
        let (mut shown, mut last) = (Vec::new(), Vec::new());
        for (new, paused, line) in [
            ("I am a very un-", false, "I am a very"),
            ("I am a very unpleasant", false, "I am a very"),
            ("I am a very unpleasant.", false, "I am a very unpleasant."),
            (
                "I am a very unpleasant pew",
                false,
                "I am a very unpleasant",
            ),
            (
                "I am a very unpleasant pupil.",
                true,
                "I am a very unpleasant pupil.",
            ),
        ] {
            let new = words(new);
            shown = steady(&shown, &last, &new, paused);
            assert_eq!(shown, words(line));
            last = new;
        }
    }
}
