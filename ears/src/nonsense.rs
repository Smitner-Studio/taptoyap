//! Whether a reading is nonsense, not merely wrong. A model can say one phrase until it runs out of
//! room, or write what no language has. Each sign lies far from real speech: none shows in Cohere's
//! readings of 510 public recordings of people speaking (the fastest speaker says 4.6 words a second).

use crate::SAMPLE_RATE;

/// Nobody says this many words a second.
const TOO_FAST: f32 = 8.0;
/// A phrase of up to `PHRASE` words said over and over, `TIMES` or more, for at least `LOOP` words.
const PHRASE: usize = 8;
const TIMES: usize = 4;
const LOOP: usize = 16;
/// One word in fewer than this many holds a half character: the model's bytes were not text. A single one in a
/// longer text is a slip, and stays to be seen where it is.
const BROKEN: usize = 20;

/// `samples` is how much sound the text was read from.
pub fn is_nonsense(text: &str, samples: usize) -> bool {
    is_broken(text) || is_unsayable(text, samples)
}

/// Whether too much of a whole text is no text.
pub fn is_broken(text: &str) -> bool {
    let half = |w: &&str| w.contains(char::REPLACEMENT_CHARACTER);
    let spoken = |w: &&str| w.contains(char::is_alphanumeric);
    let words = text.split_whitespace();
    words.clone().filter(half).count() * BROKEN > words.filter(spoken).count()
}

/// Whether nobody says this in the time of `samples`: too many words, or a loop.
pub fn is_unsayable(text: &str, samples: usize) -> bool {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    let secs = samples as f32 / SAMPLE_RATE as f32;
    (words.len() >= 10 && words.len() as f32 > TOO_FAST * secs)
        || (1..=PHRASE).any(|n| loops(&words, n))
}

/// Whether a phrase of `n` words fills a stretch long enough to be a loop.
fn loops(words: &[String], n: usize) -> bool {
    let mut run = n;
    (n..words.len()).any(|i| {
        run = if words[i] == words[i - n] { run + 1 } else { n };
        run >= LOOP.max(TIMES * n)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: f32) -> usize {
        (s * SAMPLE_RATE as f32) as usize
    }

    #[test]
    fn what_models_wrote_for_sound_they_could_not_read_is_nonsense() {
        // Cohere on 8 s of babble without speech, Whisper on 5 s of accented speech, both public recordings.
        let stuck = "I don't have a computer. ".repeat(40);
        for text in [
            stuck.as_str(),
            "Il Luk Éverson a été ge\u{fffd} dans l'exSamadibk.",
        ] {
            assert!(is_nonsense(text, secs(8.0)), "{text}");
        }
        // The loop is one however much sound there was.
        assert!(is_nonsense(&stuck, secs(30.0)));
    }

    #[test]
    fn one_broken_character_does_not_condemn_a_good_minute_and_many_do() {
        let good = "We met at the caf\u{e9} by the river and talked about the garden ".repeat(3);
        let slip = good.replacen('\u{e9}', "\u{fffd}", 1);
        assert!(!is_nonsense(&slip, secs(15.0)));
        assert!(is_nonsense(&good.replace('\u{e9}', "\u{fffd}"), secs(15.0)));
    }

    #[test]
    fn more_words_than_can_be_said_are_nonsense_and_the_fastest_speaker_is_not() {
        let text = "To the Hebrews it was a token that there would be no more universal floods";
        assert!(!is_nonsense(text, secs(3.3)));
        assert!(is_nonsense(text, secs(1.0)));
        assert!(!is_nonsense("There's a phone call from Emily", secs(0.7)));
    }

    #[test]
    fn what_people_do_say_twice_is_not_a_loop() {
        for text in [
            "",
            "no no no no no, not that one",
            "one two, one two, one two, this is a test of the microphone",
            "very very very very very very very good",
            "I know, I know, I know. We said it again and again and again.",
        ] {
            assert!(!is_nonsense(text, secs(6.0)), "{text}");
        }
    }
}
