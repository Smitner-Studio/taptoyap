//! The tidy-up's guard. A model that answers the dictation instead of cleaning it, adds words or
//! drops content is refused, and the raw words stand. Lengths are in characters, words are
//! lowercased letters and digits with apostrophes dropped.

use crate::{Error, Result};
use std::collections::HashSet;

/// The shortest dictation sent to the endpoint: under four words there is nothing to clean, and a
/// model asked to clean nothing answers the (empty) request instead.
pub const MIN_WORDS: usize = 4;

/// `out` when it is a faithful cleaning of `raw`. `glossary` are words the answer may use.
pub fn check(raw: &str, out: &str, glossary: &[String]) -> Result<String> {
    let out = out.trim();
    if out.is_empty() {
        return Err(Error::new("the answer is empty"));
    }
    let (inn, got) = (raw.trim().chars().count(), out.chars().count());
    // Punctuation, list dashes and backticks add a little; an answer adds a lot. Short input gets
    // the tighter bound, so "write a poem" cannot come back as one.
    if got as f64 > 1.5 * inn as f64 + inn.min(40) as f64 {
        return Err(Error::new(format!(
            "the answer is {got} characters for {inn} said"
        )));
    }
    let said = words(raw);
    let mut known: HashSet<String> = HashSet::new();
    for (i, w) in said.iter().enumerate() {
        known.insert(w.clone());
        if i > 0 {
            known.insert(format!("{}{w}", said[i - 1]));
        }
    }
    known.extend(glossary.iter().flat_map(|g| words(g)));
    let numbers = spoken_number(&said);
    let out_words = words(out);
    // One added word in eight lets a grammar fix through ("gonna" to "going to"); a dictation
    // under eight words gets none.
    let added = out_words
        .iter()
        .filter(|w| !(known.contains(*w) || (numbers && starts_with_digit(w))))
        .count();
    if added > said.len() / 8 {
        return Err(Error::new(format!(
            "the answer adds {added} words not said"
        )));
    }
    // The answer's last word is one of the speaker's last three: a trailing filler may go ("um",
    // "you know"), but whatever a model appends after the last word ("Okay.", "Thank you.") is
    // not theirs, and the word allowance above is no room for it. A trailing number or glossary
    // spelling may be written differently, so those pass.
    let ends_alike = numbers
        || out_words.last().is_some_and(|w| {
            said.iter().rev().take(3).any(|s| s == w)
                || glossary.iter().flat_map(|g| words(g)).any(|g| g == *w)
        });
    if !ends_alike {
        return Err(Error::new("the answer ends in words not said"));
    }
    // Fillers drop words, but not two in three: an answer or a summary does.
    if out_words.len() * 3 < said.len() {
        return Err(Error::new(format!(
            "the answer keeps {} words of {} said",
            out_words.len(),
            said.len()
        )));
    }
    // Number words are left out of the overlap: the tidy-up writes them in digits.
    let want: HashSet<String> = content_words(raw)
        .into_iter()
        .filter(|w| !spoken_number(std::slice::from_ref(w)))
        .collect();
    if want.len() >= 3 {
        let kept = content_words(out);
        // A name the words list put right ("glenn" to "Glen") is a said word kept, in its spelling.
        let spelled: HashSet<String> = glossary.iter().flat_map(|g| content_words(g)).collect();
        let respelled = kept
            .iter()
            .filter(|w| spelled.contains(*w) && !want.contains(*w))
            .count();
        let shared = kept.intersection(&want).count() + respelled;
        if shared * 2 < want.len() {
            return Err(Error::new(format!(
                "the answer keeps {shared} of {} content words",
                want.len()
            )));
        }
    }
    Ok(out.to_string())
}

pub fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

fn words(s: &str) -> Vec<String> {
    let s = s.to_lowercase().replace(['\'', '\u{2019}'], "");
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// The words of four letters or more, lowercased: fillers and particles are shorter, so a
/// faithful cleaning keeps most of these.
fn content_words(s: &str) -> HashSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(str::to_lowercase)
        .collect()
}

/// The English and German number words a dictation speaks; a match lets the cleaning write the
/// number in digits.
const NUMBER_STEMS: &[&str] = &[
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    "eleven", "twelve", "twelf", "thirt", "fift", "twent", "forty", "fort", "hundred", "thousand",
    "million", "first", "second", "third", "half", "null", "eins", "zwei", "drei", "vier", "fünf",
    "sechs", "sieb", "acht", "neun", "zehn", "elf", "zwölf", "zwanzig", "dreißig", "hundert",
    "tausend", "erste", "dritte",
];

fn spoken_number(said: &[String]) -> bool {
    said.iter()
        .any(|w| starts_with_digit(w) || NUMBER_STEMS.iter().any(|s| w.starts_with(s)))
}

fn starts_with_digit(w: &str) -> bool {
    w.chars().next().is_some_and(|c| c.is_numeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = "um so I think we should ship the build to the studio tomorrow morning";

    #[test]
    fn a_faithful_cleaning_passes() {
        let out = "So I think we should ship the build to the studio tomorrow morning.";
        assert_eq!(check(RAW, out, &[]).unwrap(), out);
    }

    #[test]
    fn a_reply_an_added_word_or_a_halved_answer_is_refused() {
        assert!(check(RAW, "It seems the text is empty.", &[]).is_err());
        assert!(check(RAW, "", &[]).is_err());
        let added = "So I think we should definitely ship the very first build to the studio tomorrow morning.";
        assert!(check(RAW, added, &[]).is_err());
        assert!(check(RAW, "So I think we should ship.", &[]).is_err());
    }

    #[test]
    fn a_closing_phrase_the_speaker_did_not_say_is_refused_however_long_the_dictation() {
        let raw = "um so I think we should ship the build to the studio tomorrow morning and then \
                   write the notes for the release before we all go home";
        let clean = "So I think we should ship the build to the studio tomorrow morning and then \
                     write the notes for the release before we all go home.";
        assert!(check(raw, clean, &[]).is_ok());
        for tail in ["Okay.", "Thank you.", "Thanks for watching!"] {
            assert!(
                check(raw, &format!("{clean} {tail}"), &[]).is_err(),
                "{tail}"
            );
        }
    }

    #[test]
    fn a_trailing_filler_the_cleaning_strips_still_passes() {
        let raw = "so I think we should ship the build to the studio on Friday um yeah";
        let out = "So I think we should ship the build to the studio on Friday.";
        assert!(check(raw, out, &[]).is_ok());
    }

    #[test]
    fn names_put_right_from_the_glossary_are_not_lost_content() {
        // Three of the five content words are respelled: the model did what it was asked.
        let raw = "ask glenn and lindah about the hyperland config";
        let out = "Ask Glen and Linda about the Hyprland config.";
        let glossary = ["Glen", "Linda", "Hyprland"].map(String::from);
        assert_eq!(check(raw, out, &glossary).unwrap(), out);
    }

    #[test]
    fn a_glossary_spelling_is_not_an_added_word() {
        let raw = "ask glenn and lindah about the studio build";
        let out = "Ask Glen and Linda about the studio build.";
        assert!(check(raw, out, &[]).is_err());
        assert!(check(raw, out, &["Glen".into(), "Linda".into()]).is_ok());
    }
}
