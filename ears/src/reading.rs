//! How a yap that is over is read, whatever reads it: piece by piece, and once more if that made no sense. When and on
//! which thread is the app's; it gives each read of a piece as a call, which it may time.

use crate::nonsense::{is_broken, is_unsayable};
use crate::{Error, Result};

/// The yap read as nonsense or not at all: the words are of a second choice, or there are none.
pub const UNSURE: &str = "not all could be made out";

/// The parts of a text as one, those with no words left out.
pub fn joined(parts: &[String]) -> String {
    let parts = parts.iter().map(String::as_str).filter(|p| !p.is_empty());
    parts.collect::<Vec<_>>().join(" ")
}

/// The words of `pieces`, and whether any is nonsense for its length: in a long yap too many words for one piece are
/// not too many for the whole. Broken characters count in the whole text, so `or_again` looks for them.
pub fn read_pieces(
    pieces: &[Vec<f32>],
    mut read: impl FnMut(&[f32]) -> Result<String>,
) -> Result<(String, bool)> {
    let (mut texts, mut nonsense) = (Vec::new(), false);
    for piece in pieces {
        let text = read(piece)?;
        nonsense |= is_unsayable(&text, piece.len());
        texts.push(text);
    }
    Ok((joined(&texts), nonsense))
}

/// The words of a yap after its `first` reading, and what is wrong with them. What was not read, or reads as nonsense,
/// is read once more if `again` has other pieces of it to read (`Engine::other_pieces`); a text that is still nonsense
/// is an error. Without other pieces nothing better is to be had of the same sound: the text stands, and that is said.
pub fn or_again(
    first: Result<(String, bool)>,
    again: impl FnOnce() -> Option<Result<(String, bool)>>,
) -> Result<(String, Option<Error>)> {
    let good = |(text, nonsense): &(String, bool)| !nonsense && !is_broken(text);
    let why = match &first {
        Ok(read) if good(read) => None,
        Ok(_) => Some("it read as nonsense".to_string()),
        Err(e) => Some(e.to_string()),
    };
    let Some(why) = why else {
        return first.map(|(text, _)| (text, None));
    };
    let why = Error::new(format!("{UNSURE}: {why}"));
    let text = match again() {
        Some(second) => second.ok().filter(good).ok_or_else(|| why.clone())?.0,
        None => first?.0,
    };
    Ok((text, Some(why)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_character_is_judged_in_the_whole_text_and_too_many_words_in_their_piece() {
        let second = 16_000;
        let many = "we met by the river and talked ".repeat(3);
        let texts = ["caf\u{fffd}", many.as_str()];
        let pieces = [vec![0.0; second], vec![0.0; 10 * second]];
        let read = |pieces: &[Vec<f32>]| {
            let mut texts = texts.iter();
            let read = read_pieces(pieces, |_| Ok(texts.next().unwrap().to_string()));
            or_again(read, || None).unwrap().1
        };
        assert_eq!(read(&pieces), None);
        assert!(read(&pieces[..1]).is_some());
        // The same words in one second, with a minute of sound before them.
        assert!(read(&[vec![0.0; 60 * second], vec![0.0; second]]).is_some());
    }
}
