//! How a word was said, beside what it was. An engine answers a read with `Said`: its text (what
//! is typed, untouched) and the same words with the model's confidence and where each lies in the
//! audio. The transcriber then measures each word's loudness from the audio it was handed. Only the
//! pop-up's preview looks at any of this; the typed text is the plain text.

use crate::phrase;
use std::ops::Range;

/// A word is bold when it is this many dB above the yap's median word. Measured on a spoken
/// sentence with one stressed word: through Parakeet that word read 7 dB over the median and the
/// next loudest 4; in 0.8 s windows of the audio (a Whisper refresh) its window read 7.6 and no
/// other more than 2.1.
pub const LOUD_DB: f32 = 6.0;
/// The one rule for a word the model is unsure of: its confidence is under this. The pop-up
/// underlines such a word, and the list of words to teach the app is made from the same ones.
/// Measured through Parakeet: a mumbled word read 0.83 to 0.88, the words said clearly 0.95 and up
/// (0.92 at the lowest while a guess was still forming).
pub const UNSURE: f32 = 0.9;
/// Loudness is judged against the yap's own median, which needs this many measured words to mean
/// anything: fewer, and no word is loud.
const BASELINE_WORDS: usize = 4;
/// A refresh with less new audio than this (100 ms) says nothing of how its words were said.
const MIN_REFRESH: usize = 1600;

/// One word as heard. `confidence` is the least sure of its tokens, absent when the model gives
/// none; `span` is its place in the audio that was read (samples); `level` is its loudness in
/// dBFS, set by the transcriber from that span.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Word {
    pub text: String,
    pub confidence: Option<f32>,
    pub span: Option<Range<usize>>,
    pub level: Option<f32>,
}

impl Word {
    pub fn plain(text: &str) -> Word {
        Word {
            text: text.to_string(),
            ..Default::default()
        }
    }
}

/// An engine's reading: the text, and its words (the same ones, as many).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Said {
    pub text: String,
    pub words: Vec<Word>,
}

impl Said {
    /// Words with nothing known of how they were said: what a server gives.
    pub fn plain(text: String) -> Said {
        let words = text.split_whitespace().map(Word::plain).collect();
        Said { text, words }
    }

    /// `text` with the model's `words`, if they are exactly the words of the text; otherwise plain
    /// (a mismatch could only style the wrong word).
    pub fn with(text: String, words: Vec<Word>) -> Said {
        let same = words.len() == text.split_whitespace().count()
            && words
                .iter()
                .zip(text.split_whitespace())
                .all(|(w, t)| w.text == t);
        if same {
            Said { text, words }
        } else {
            Said::plain(text)
        }
    }

    /// Each word as `text:confidence:dBFS` (a dash for what is absent), for `TAPTOYAP_TRACE`.
    pub fn brief(&self) -> String {
        let one = |v: Option<f32>, places: usize| v.map_or("-".into(), |v| format!("{v:.places$}"));
        let words = self
            .words
            .iter()
            .map(|w| format!("{}:{}:{}", w.text, one(w.confidence, 2), one(w.level, 0)));
        words.collect::<Vec<_>>().join(" ")
    }

    /// Whether the model placed every word in the audio.
    pub fn timed(&self) -> bool {
        !self.words.is_empty() && self.words.iter().all(|w| w.span.is_some())
    }

    /// Set each word's loudness from `audio`, the audio the words were read from, over the span
    /// the model gave it.
    pub fn measure(&mut self, audio: &[f32]) {
        for w in &mut self.words {
            w.level = w.span.clone().and_then(|s| {
                let (a, b) = (s.start.min(audio.len()), s.end.min(audio.len()));
                (a < b).then(|| phrase::db(&audio[a..b]))
            });
        }
    }
}

/// The loudness of words no model timed (Whisper gives segments only), per refresh instead of per
/// word: the audio since `since`, where the previous reading of this piece ended, is what the words
/// new in this reading were said over, so each takes its level, and the words before them, `kept`,
/// keep the level they had.
pub fn measure_refresh(words: &mut [Word], audio: &[f32], since: usize, kept: &[Option<f32>]) {
    let new = &audio[since.min(audio.len())..];
    let fresh = (new.len() >= MIN_REFRESH).then(|| phrase::db(new));
    for (i, w) in words.iter_mut().enumerate() {
        w.level = kept.get(i).copied().unwrap_or(fresh);
    }
}

/// Whether the model's confidence in a word is low enough to call it unsure.
pub fn is_unsure(confidence: Option<f32>) -> bool {
    confidence.is_some_and(|p| p < UNSURE)
}

/// How the preview draws one word, apart from its being the newest: bold when it was said loudly,
/// underlined when the model was unsure of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Look {
    pub bold: bool,
    pub unsure: bool,
}

/// The look of each of `words`, judged against the median loudness of `heard` (the yap's words
/// before them) and themselves. A word's look is fixed when it lands: the caller keeps it, so a
/// later change of the median never restyles a word on the line.
pub fn looks(heard: &[Word], words: &[Word]) -> Vec<Look> {
    let mut levels: Vec<f32> = heard.iter().chain(words).filter_map(|w| w.level).collect();
    levels.sort_by(f32::total_cmp);
    let median = (levels.len() >= BASELINE_WORDS).then(|| levels[levels.len() / 2]);
    words
        .iter()
        .map(|w| {
            let over = median.zip(w.level).map_or(0.0, |(m, l)| l - m);
            Look {
                bold: over >= LOUD_DB,
                unsure: is_unsure(w.confidence),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, level: f32, confidence: Option<f32>) -> Word {
        Word {
            text: text.into(),
            confidence,
            span: None,
            level: Some(level),
        }
    }

    /// A second of quiet speech-like tone with one word 0.3 s long four times as loud.
    fn clip() -> (Vec<f32>, Vec<Range<usize>>) {
        let mut audio = vec![0.0; 16_000 * 2];
        let spans: Vec<Range<usize>> = (0..5).map(|i| i * 6400..i * 6400 + 4800).collect();
        for (i, s) in spans.iter().enumerate() {
            let amp = if i == 2 { 0.4 } else { 0.1 };
            for n in s.clone() {
                audio[n] = amp * (n as f32 * 0.3).sin();
            }
        }
        (audio, spans)
    }

    #[test]
    fn loudness_is_measured_per_word_from_its_span() {
        let (audio, spans) = clip();
        let mut said = Said::with(
            "one two three four five".into(),
            "one two three four five"
                .split(' ')
                .zip(spans)
                .map(|(t, span)| Word {
                    span: Some(span),
                    ..Word::plain(t)
                })
                .collect(),
        );
        assert!(said.timed());
        said.measure(&audio);
        let levels: Vec<f32> = said.words.iter().map(|w| w.level.unwrap()).collect();
        assert!((levels[2] - levels[0] - 12.0).abs() < 0.5, "{levels:?}");
        let look = looks(&[], &said.words);
        assert_eq!(
            look.iter().map(|l| l.bold).collect::<Vec<_>>(),
            [false, false, true, false, false]
        );
    }

    #[test]
    fn a_refresh_gives_its_new_words_the_loudness_of_the_audio_since_the_last_one() {
        // Two seconds of quiet, then half a second four times as loud: the next reading's words.
        let mut audio = vec![0.0; 32_000 + 8_000];
        for (n, s) in audio.iter_mut().enumerate() {
            *s = if n < 32_000 { 0.1 } else { 0.4 } * (n as f32 * 0.3).sin();
        }
        let audio = &audio[..];
        let mut words = Said::plain("a b c d".into()).words;
        // The reading before had two words, at -23 dBFS; the audio since it is the loud part.
        measure_refresh(&mut words, audio, 32_000, &[Some(-23.0), Some(-23.0)]);
        let levels: Vec<f32> = words.iter().map(|w| w.level.unwrap()).collect();
        assert_eq!(
            &levels[..2],
            [-23.0, -23.0],
            "words already shown keep theirs"
        );
        assert!(
            levels[2] > -23.0 + 6.0 && levels[2] == levels[3],
            "{levels:?}"
        );
        // Too little new audio says nothing, and an unmeasured word stays unmeasured.
        let mut again = Said::plain("a b".into()).words;
        measure_refresh(&mut again, audio, audio.len() - 100, &[]);
        assert!(again.iter().all(|w| w.level.is_none()));
    }

    #[test]
    fn a_loud_word_is_bold_and_only_bold() {
        let words = [
            word("a", -30.0, None),
            word("b", -30.0, None),
            word("c", -30.0, None),
            word("d", -23.0, None),
            word("e", -19.0, None),
        ];
        let l = looks(&[], &words);
        assert_eq!(
            l.iter().map(|l| l.bold).collect::<Vec<_>>(),
            [false, false, false, true, true]
        );
        assert_eq!(l[0], Look::default());
    }

    #[test]
    fn an_unsure_word_is_marked_and_an_absent_confidence_is_plain() {
        let words = [
            word("a", -30.0, Some(0.2)),
            word("b", -30.0, Some(0.9)),
            word("c", -30.0, None),
        ];
        let l = looks(&[], &words);
        assert_eq!(
            l.iter().map(|l| l.unsure).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert!(is_unsure(Some(UNSURE - 0.01)) && !is_unsure(Some(UNSURE)) && !is_unsure(None));
    }

    #[test]
    fn too_few_words_have_no_baseline_so_none_is_loud() {
        let words = [word("a", -40.0, None), word("b", -10.0, None)];
        assert!(looks(&[], &words).iter().all(|l| *l == Look::default()));
    }

    #[test]
    fn words_that_do_not_match_the_text_are_plain() {
        let said = Said::with("hello there".into(), vec![word("hello", -20.0, Some(0.1))]);
        assert_eq!(said.words, Said::plain("hello there".into()).words);
        assert!(said.words.iter().all(|w| w.confidence.is_none()));
    }
}
