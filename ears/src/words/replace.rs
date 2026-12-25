//! Putting right what a speech model wrote for a name: a whole word, or several, that stands in the
//! list under `said` becomes its `term`. Only the forms the person wrote count, in any capitals:
//! nothing is guessed from a likeness and nothing is learned. The text is gone through once and what
//! was put in is not read again. The app does this over the final reading, whichever engine made it,
//! and over the pop-up's words.

use super::Word;
use crate::Word as Heard;
use std::ops::Range;

struct Form {
    /// As `fold` leaves it.
    heard: String,
    /// What is written in its place; none for a term, which is left as it stands, so that no form
    /// within it is put right ("Nova" in "Casa Nova").
    term: Option<String>,
}

pub struct Spelling {
    /// The longest first.
    forms: Vec<Form>,
}

impl Spelling {
    pub fn new(words: &[Word]) -> Spelling {
        let said = words.iter().flat_map(|w| {
            w.said.iter().map(move |s| Form {
                heard: fold(s),
                term: Some(w.term.clone()),
            })
        });
        let terms = words.iter().map(|w| Form {
            heard: fold(&w.term),
            term: None,
        });
        let mut forms: Vec<Form> = said
            .chain(terms)
            .filter(|f| f.heard.contains(char::is_alphanumeric))
            .collect();
        // Of two that are as long the first stays first: a `said` before a term, then the file's order.
        forms.sort_by_key(|f| std::cmp::Reverse(f.heard.chars().count()));
        Spelling { forms }
    }

    /// `text` with every form put right, and all else as it was.
    pub fn text(&self, text: &str) -> String {
        let (mut out, mut from) = (String::with_capacity(text.len()), 0);
        for (place, term) in self.find(text) {
            out.push_str(&text[from..place.start]);
            out.push_str(term.unwrap_or(&text[place.clone()]));
            from = place.end;
        }
        out.push_str(&text[from..]);
        out
    }

    /// The same over the pop-up's words. A term takes the look of the first word it stands for.
    pub fn shown(&self, words: Vec<Heard>) -> Vec<Heard> {
        let texts: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        let line = texts.join(" ");
        let found = self.find(&line);
        if found.is_empty() {
            return words;
        }
        let (mut out, mut i, mut from) = (Vec::with_capacity(words.len()), 0, 0);
        while i < words.len() {
            // The words up to the next gap that is in no form.
            let first = i;
            let mut end = from + words[i].text.len();
            while found.iter().any(|(p, _)| p.start < end && end < p.end) {
                i += 1;
                end += 1 + words[i].text.len();
            }
            i += 1;
            let piece = &line[from..end];
            let right = self.text(piece);
            if right == piece {
                out.extend_from_slice(&words[first..i]);
            } else {
                out.extend(right.split_whitespace().map(|text| Heard {
                    text: text.to_string(),
                    ..words[first].clone()
                }));
            }
            from = end + 1;
        }
        out
    }

    /// Where the forms stand in `text`, from the left, and what each becomes.
    fn find(&self, text: &str) -> Vec<(Range<usize>, Option<&str>)> {
        let (mut found, mut from) = (Vec::new(), 0);
        for (at, _) in text.char_indices() {
            if at < from || !begins(&text[..at]) {
                continue;
            }
            let form = self.forms.iter().find_map(|f| {
                let place = at..at + length(&f.heard, &text[at..])?;
                let whole = ends(&text[place.end..]) && !in_address(text, &place);
                whole.then_some((place, f.term.as_deref()))
            });
            if let Some(form) = form {
                from = form.0.end;
                found.push(form);
            }
        }
        found
    }
}

/// `text` in small letters with one space for every gap: how forms and terms are compared.
pub fn fold(text: &str) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| w.chars().flat_map(char::to_lowercase).collect())
        .collect();
    words.join(" ")
}

/// How much of the start of `text` is `form` (folded), if it starts with it.
fn length(form: &str, text: &str) -> Option<usize> {
    let mut form = form.chars();
    let mut text_left = text.chars();
    while let Some(want) = form.next() {
        let c = text_left.next()?;
        if want == ' ' {
            if !c.is_whitespace() {
                return None;
            }
            text_left = text_left.as_str().trim_start().chars();
            continue;
        }
        let mut small = c.to_lowercase();
        if small.next() != Some(want) || small.any(|c| form.next() != Some(c)) {
            return None;
        }
    }
    Some(text.len() - text_left.as_str().len())
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}')
}

/// What joins two parts to an address or a path when a letter stands on both sides.
fn joint(c: char) -> bool {
    matches!(c, '.' | '@' | '/' | '\\')
}

/// Whether `place` is part of an address or a path: a joint stands between two parts of what is written
/// around it without a gap, as in "my-name.com", "name+news@host" and "~/name".
fn in_address(text: &str, place: &Range<usize>) -> bool {
    let part = |c: char| in_word(c) || joint(c) || "-+~:?=&#".contains(c);
    let from = text[..place.start].trim_end_matches(part).len();
    let to = text.len() - text[place.end..].trim_start_matches(part).len();
    text[from..to].match_indices(joint).any(|(i, c)| {
        let i = from + i;
        !place.contains(&i)
            && text[..i].ends_with(|c: char| in_word(c) || c == '~')
            && text[i + c.len()..].starts_with(in_word)
    })
}

/// Whether a word can begin after `before`: not within one and not after the apostrophe of "O'Brien".
fn begins(before: &str) -> bool {
    let mut back = before.chars().rev();
    match back.next() {
        Some(c) if apostrophe(c) => !back.next().is_some_and(in_word),
        c => !c.is_some_and(in_word),
    }
}

/// Whether a word has ended before `after`. The endings of "Ann's" and "Ann'll" are not the name's; the one of
/// "don't" is the word's own.
fn ends(after: &str) -> bool {
    let mut rest = after.chars();
    match rest.next() {
        Some(c) if apostrophe(c) => {
            let ending: String = rest.take_while(|c| in_word(*c)).collect();
            let ending = ending.to_lowercase();
            matches!(ending.as_str(), "" | "s" | "ll" | "d" | "ve" | "re" | "m")
        }
        c => !c.is_some_and(in_word),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(term: &str, said: &[&str]) -> Word {
        Word {
            said: said.iter().map(|s| s.to_string()).collect(),
            ..Word::new(term)
        }
    }

    fn list() -> Spelling {
        Spelling::new(&[
            word("Quorvane", &["core vein", "corvane", "quorvane"]),
            word("Zuriqua", &["zurika", "core vein zurika", "Zur-Ica"]),
            word("Tap to Mip", &["tap to mitt", "mip", "don", " ", ""]),
            word("Elza Zurika", &[]),
        ])
    }

    #[test]
    fn a_whole_word_under_said_becomes_its_term_and_all_else_stays() {
        for (heard, typed) in [
            ("I asked corvane today", "I asked Quorvane today"),
            // Any capitals, several words, and what follows a word.
            (
                "CORVANE, Corvane's. (corvane)",
                "Quorvane, Quorvane's. (Quorvane)",
            ),
            (
                "Corvane\u{2019}s and corvane'll",
                "Quorvane\u{2019}s and Quorvane'll",
            ),
            (
                "Ask Core  Vein? The core\nvein-made one",
                "Ask Quorvane? The Quorvane-made one",
            ),
            ("quorvane", "Quorvane"),
            ("the zur-ica", "the Zuriqua"),
            // Not a whole word, or not the form as it was written.
            ("corvanes xcorvane corvane_2", "corvanes xcorvane corvane_2"),
            (
                "core, vein; core veins; hardcore vein",
                "core, vein; core veins; hardcore vein",
            ),
            ("core-vein, zur ica", "core-vein, zur ica"),
            ("I don't, O'don", "I don't, O'don"),
            // Part of an address or of a path.
            (
                "info@corvane, corvane.example",
                "info@corvane, corvane.example",
            ),
            ("a/mip b.mip mip/a", "a/mip b.mip mip/a"),
            (
                "corvane-made.example, corvane+news@x",
                "corvane-made.example, corvane+news@x",
            ),
            (
                "x@my-corvane, ~/corvane, ~/a/mip-b",
                "x@my-corvane, ~/corvane, ~/a/mip-b",
            ),
            (
                "x.example/?q=corvane&r=mip, x.example/#corvane, x.example:corvane, C:\\a\\corvane",
                "x.example/?q=corvane&r=mip, x.example/#corvane, x.example:corvane, C:\\a\\corvane",
            ),
            ("corvane: yes, corvane?", "Quorvane: yes, Quorvane?"),
            (
                "corvane-made. It, corvane+mip",
                "Quorvane-made. It, Quorvane+Tap to Mip",
            ),
            (
                "@corvane ... corvane. /mip",
                "@Quorvane ... Quorvane. /Tap to Mip",
            ),
            // A name of the list that is right already is left whole, whatever is in it.
            ("Tap to Mip and mip", "Tap to Mip and Tap to Mip"),
            ("Elza Zurika met Zurika", "Elza Zurika met Zuriqua"),
            // The longest form wins, and what was put in is not read again.
            ("core vein zurika", "Zuriqua"),
            ("tap to mitt", "Tap to Mip"),
            // Letters that change their length with their case.
            (
                "\u{130}corvane \u{130} corvane",
                "\u{130}corvane \u{130} Quorvane",
            ),
            ("", ""),
        ] {
            assert_eq!(list().text(heard), typed, "{heard:?}");
        }
        assert_eq!(Spelling::new(&[]).text("core  vein"), "core  vein");
    }

    #[test]
    fn the_pop_up_shows_the_same_words_and_keeps_how_the_others_were_said() {
        let said = |text: &str| -> Vec<Heard> {
            let words = text.split_whitespace().enumerate();
            words
                .map(|(i, w)| Heard {
                    level: Some(i as f32),
                    ..Heard::plain(w)
                })
                .collect()
        };
        for heard in [
            "I asked core vein's man",
            "core vein",
            "tap to mitt, corvane, and on",
            "Tap to Mip is core veins",
            "nothing of the list",
            "",
        ] {
            let shown = list().shown(said(heard));
            let line: Vec<_> = shown.iter().map(|w| w.text.as_str()).collect();
            assert_eq!(line.join(" "), list().text(heard));
        }
        let levels = |text: &str| -> Vec<f32> {
            let shown = list().shown(said(text));
            shown.iter().map(|w| w.level.unwrap()).collect()
        };
        assert_eq!(levels("I asked core vein's man"), [0.0, 1.0, 2.0, 4.0]);
        assert_eq!(levels("a mip b"), [0.0, 1.0, 1.0, 1.0, 2.0]);
        assert_eq!(levels("Tap to Mip b"), [0.0, 1.0, 2.0, 3.0]);
    }

    /// The line grows guess by guess: a name stands from the guess that has it whole, and stays.
    #[test]
    fn a_name_on_the_growing_line_does_not_come_and_go() {
        let line = |text: &str| -> String {
            let words = text.split_whitespace().map(Heard::plain).collect();
            let shown = list().shown(words);
            let texts: Vec<_> = shown.into_iter().map(|w| w.text).collect();
            texts.join(" ")
        };
        let heard = [
            "ask",
            "ask core",
            "ask core vein",
            "ask core vein to",
            "ask core vein to come",
        ];
        let shown = [
            "ask",
            "ask core",
            "ask Quorvane",
            "ask Quorvane to",
            "ask Quorvane to come",
        ];
        assert_eq!(heard.map(line), shown);
    }
}
