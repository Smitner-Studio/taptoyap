//! The names and terms a yap must spell right, one JSON object per line (schema: `words.schema.json`, kept in
//! step with `Word` by a test), and what puts them right in a text (`Spelling`). Where they are kept is the app's concern.

mod replace;

pub use replace::Spelling;
use replace::fold;

use serde::Deserialize;
use std::collections::HashMap;

/// How many terms the speech model is told. Whisper keeps the last 223 tokens of a longer prompt;
/// sixty everyday names and tools came to 225, so the cap does not make the prompt fit, and
/// `prompt` puts the terms the person ordered first where the cut reaches last.
pub const PROMPT_TERMS: usize = 60;

/// The longest term a speech model is told, in letters: Cohere's library keeps the rest of a term for each piece of it, so
/// the room grows with the square, and 100,000 letters would take some 1.5 GB at every reading.
const TOLD_LETTERS: usize = 100;

/// Whether a speech model can be told `term`. A zero byte in it would make the library refuse every reading.
fn tellable(term: &str) -> bool {
    !term.contains('\0') && term.chars().nth(TOLD_LETTERS).is_none()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    /// The word as it is written.
    pub term: String,
    /// How the speech model wrongly writes the word: put right in every text where the app uses
    /// `Spelling`, and told to the tidy-up. The speech model is never told it.
    #[serde(default)]
    pub said: Vec<String>,
    /// For the person who keeps the file; never sent anywhere.
    #[serde(default)]
    pub note: Option<String>,
}

impl Word {
    pub fn new(term: &str) -> Word {
        Word {
            term: term.into(),
            said: vec![],
            note: None,
        }
    }
}

/// The words in `text` and, for each line skipped, `line N: <what is wrong>`. Blank lines are
/// ignored; an unknown field, a wrong type, a missing or empty `term` skips the line. With `fix`
/// (the app uses `Spelling`) so does a blank `term`, and a form under `said` that spells another
/// line's `term`, or that an earlier line has for another term, is left out and reported the same way;
/// the rest of its line stays. So does the line of a `term` that no speech model can be told, which is reported too.
pub fn parse(text: &str, fix: bool) -> (Vec<Word>, Vec<String>) {
    let (mut words, mut errors) = (vec![], vec![]);
    let mut terms = vec![];
    for (i, line) in text
        .lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
    {
        // Through a Value, because serde reads a JSON array as a struct's fields in order, which
        // the schema (an object per line) does not allow.
        let word = serde_json::from_str::<serde_json::Value>(line).and_then(|v| match v {
            serde_json::Value::Object(_) => serde_json::from_value::<Word>(v),
            _ => Err(serde::de::Error::custom("a line is one JSON object")),
        });
        match word {
            Ok(w) if w.term.is_empty() || fix && w.term.trim().is_empty() => {
                errors.push((i, "term is empty".to_string()))
            }
            Ok(w) => {
                if !tellable(&w.term) {
                    let what = format!("a term over {TOLD_LETTERS} letters or with a zero byte");
                    errors.push((i, format!("{what} is told to no speech model")));
                }
                terms.push((fold(&w.term), w.term.clone()));
                words.push((i, w));
            }
            Err(e) => {
                // serde's own text names the field in backticks and may end with a column.
                let e = e.to_string();
                let what = e.split(" at line ").next().unwrap_or(&e).replace('`', "\"");
                errors.push((i, what));
            }
        }
    }
    // Each form that is taken: by which line, for which term.
    let mut taken: HashMap<String, (usize, String)> = HashMap::new();
    for (i, w) in words.iter_mut().filter(|_| fix) {
        let (line, term) = (*i, w.term.clone());
        w.said.retain(|s| {
            let form = fold(s);
            if form.is_empty() {
                return true;
            }
            let first = taken.get(&form).filter(|(_, by)| *by != term);
            let why = if terms.iter().any(|(f, t)| *f == form && *t != term) {
                "it is the term of another line".to_string()
            } else if let Some((first, _)) = first {
                format!("line {} has it already", first + 1)
            } else {
                taken.entry(form).or_insert_with(|| (line, term.clone()));
                return true;
            };
            errors.push((line, format!("said \"{s}\" is left out, {why}")));
            false
        });
    }
    errors.sort_by_key(|(i, _)| *i);
    let said = |(i, what): (usize, String)| format!("line {}: {what}", i + 1);
    (
        words.into_iter().map(|(_, w)| w).collect(),
        errors.into_iter().map(said).collect(),
    )
}

/// The terms as a sentence for a speech model to expect, the first `PROMPT_TERMS` in file order: a
/// bare comma-joined vocabulary came back without punctuation and once lost a phrase. They are
/// written last first: a prompt too long for the model is cut at its start (Whisper keeps its last
/// 223 tokens, and sixty terms of a few tokens each can pass that), so the first terms of the
/// file, the most needed, are the last to go.
pub fn prompt(words: &[Word]) -> Option<String> {
    let mut terms: Vec<_> = words
        .iter()
        .filter(|w| tellable(&w.term))
        .take(PROMPT_TERMS)
        .map(|w| w.term.as_str())
        .collect();
    terms.reverse();
    (!terms.is_empty()).then(|| format!("Names used: {}.", terms.join(", ")))
}

/// How many terms Cohere is told. At each reading its library writes down every first piece of the list for every place within
/// the listed words, so time and room grow with the square of the list: 471 names took 3 ms, ten thousand would take seconds.
pub const LEANT_TERMS: usize = 500;

/// The terms Cohere leans towards while it reads, the first `LEANT_TERMS` in file order.
pub fn leant(words: &[Word]) -> Vec<String> {
    words
        .iter()
        .filter(|w| tellable(&w.term))
        .take(LEANT_TERMS)
        .map(|w| w.term.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn of_a_long_list_cohere_is_told_the_top_and_of_an_empty_one_nothing() {
        let words: Vec<_> = (0..600).map(|i| Word::new(&format!("w{i}"))).collect();
        assert!(leant(&[]).is_empty());
        assert_eq!(leant(&words[..77]).len(), 77);
        let told = leant(&words);
        assert_eq!((told.len(), told[499].as_str()), (LEANT_TERMS, "w499"));
    }

    #[test]
    fn a_term_too_long_or_with_a_zero_byte_is_told_to_no_model_and_the_rest_of_the_list_is() {
        let (long, most) = ("x".repeat(TOLD_LETTERS + 1), "é".repeat(TOLD_LETTERS));
        let text = format!(
            "{{\"term\":\"Glen\"}}\n{{\"term\":\"{long}\",\"said\":[\"ex\"]}}\n\
             {{\"term\":\"a\\u0000b\"}}\n{{\"term\":\"{most}\"}}\n"
        );
        let (words, errors) = parse(&text, true);
        assert_eq!(leant(&words), ["Glen", &most]);
        assert_eq!(prompt(&words), Some(format!("Names used: {most}, Glen.")));
        // Their lines stay, for what is under `said`, and are named.
        assert_eq!((words.len(), words[1].said.len()), (4, 1));
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[0].starts_with("line 2: ") && errors[1].starts_with("line 3: "));
    }

    #[test]
    fn a_bad_line_is_skipped_with_its_line_and_field_and_the_rest_load() {
        let text = "{\"term\":\"Glen\"}\n\n{\"term\":\"Smitner\",\"said\":[\"smit ner\"],\"note\":\"studio\"}\n\
                    {\"trem\":\"x\"}\nnot json\n{\"said\":[\"y\"]}\n{\"term\":\"\"}\n{\"term\":\"Linda\"}\n";
        let (words, errors) = parse(text, true);
        let terms: Vec<_> = words.iter().map(|w| w.term.as_str()).collect();
        assert_eq!(terms, ["Glen", "Smitner", "Linda"]);
        assert_eq!(words[1].said, ["smit ner"]);
        assert_eq!(errors.len(), 4, "{errors:?}");
        assert!(
            errors[0].starts_with("line 4: unknown field \"trem\""),
            "{errors:?}"
        );
        assert!(errors[1].starts_with("line 5: "), "{errors:?}");
        assert!(
            errors[2].starts_with("line 6: missing field \"term\""),
            "{errors:?}"
        );
        assert_eq!(errors[3], "line 7: term is empty");
    }

    /// The terms of `words`, each with what is left under its `said`.
    fn left(words: &[Word]) -> Vec<(&str, Vec<&str>)> {
        words
            .iter()
            .map(|w| (w.term.as_str(), w.said.iter().map(String::as_str).collect()))
            .collect()
    }

    #[test]
    fn a_said_that_is_another_entrys_term_is_left_out_and_its_line_stays() {
        let text = "{\"term\":\"Quorvane\",\"said\":[\"corvane\",\"tap  to Mip\"]}\n{\"trem\":\"x\"}\n\
                    {\"term\":\"Tap to Mip\",\"said\":[\"tap to mip\"]}\n\
                    {\"term\":\"Zuriqua\",\"said\":[\"QUORVANE\"]}\n{\"term\":\"Elza\"}\n";
        let (words, errors) = parse(text, true);
        assert_eq!(
            left(&words),
            [
                ("Quorvane", vec!["corvane"]),
                // Its own term is no other's.
                ("Tap to Mip", vec!["tap to mip"]),
                ("Zuriqua", vec![]),
                ("Elza", vec![]),
            ]
        );
        assert_eq!(errors.len(), 3, "{errors:?}");
        assert_eq!(
            errors[0],
            "line 1: said \"tap  to Mip\" is left out, it is the term of another line"
        );
        assert!(errors[1].starts_with("line 2: "), "{errors:?}");
        assert_eq!(
            errors[2],
            "line 4: said \"QUORVANE\" is left out, it is the term of another line"
        );
    }

    #[test]
    fn a_said_that_two_lines_share_is_the_first_ones_and_both_lines_stay() {
        let text = "{\"term\":\"Quorvane\",\"said\":[\"corvane\",\"Corvane\"]}\n\n\
                    {\"term\":\"Zuriqua\",\"said\":[\"zurika\",\"CORVANE\"]}\n\
                    {\"term\":\"Quorvane\",\"said\":[\"corvane\"]}\n";
        let (words, errors) = parse(text, true);
        assert_eq!(
            left(&words),
            [
                ("Quorvane", vec!["corvane", "Corvane"]),
                ("Zuriqua", vec!["zurika"]),
                // One term may stand on two lines.
                ("Quorvane", vec!["corvane"]),
            ]
        );
        assert_eq!(
            errors,
            ["line 3: said \"CORVANE\" is left out, line 1 has it already"]
        );
    }

    #[test]
    fn a_said_that_is_another_entrys_term_in_other_capitals_is_left_out() {
        let text = "{\"term\":\"Zuriq\"}\n{\"term\":\"ZURIQ\",\"said\":[\"zuriq\",\"zurik\"]}\n";
        let (words, errors) = parse(text, true);
        assert_eq!(left(&words), [("Zuriq", vec![]), ("ZURIQ", vec!["zurik"])]);
        assert_eq!(
            errors,
            ["line 2: said \"zuriq\" is left out, it is the term of another line"]
        );
    }

    #[test]
    fn the_prompt_has_the_first_sixty_terms() {
        let many: Vec<_> = (0..PROMPT_TERMS + 5)
            .map(|i| Word::new(&format!("w{i}")))
            .collect();
        let p = prompt(&many).unwrap();
        assert!(p.contains(&format!("w{}, ", PROMPT_TERMS - 1)) && p.contains("w1, w0."));
        assert!(!p.contains(&format!("w{PROMPT_TERMS}")));
        // A model keeps the end of a prompt too long for it (Whisper its last 223 tokens), so
        // the first terms of the file, the most needed, are the end and the last to go.
        let kept = &p[p.len() - 12..];
        assert!(kept.ends_with("w2, w1, w0."), "{kept:?}");
        assert_eq!(prompt(&[]), None);
    }

    /// Whether `v` fits `schema`, for the keywords `words.schema.json` uses and no others (an
    /// unknown keyword panics, so the schema cannot grow a rule the parser does not have).
    fn fits(schema: &Value, v: &Value) -> bool {
        let s = schema.as_object().unwrap();
        s.iter().all(|(k, want)| match k.as_str() {
            "$schema" | "$id" | "title" | "description" | "examples" => true,
            "type" => match want.as_str().unwrap() {
                "object" => v.is_object(),
                "array" => v.is_array(),
                "string" => v.is_string(),
                t => panic!("type {t}"),
            },
            "pattern" => {
                assert_eq!(want, r"\S");
                v.as_str().is_none_or(|s| !s.trim().is_empty())
            }
            "required" => want
                .as_array()
                .unwrap()
                .iter()
                .all(|f| v.get(f.as_str().unwrap()).is_some()),
            "additionalProperties" => {
                assert_eq!(want, false);
                let known = s["properties"].as_object().unwrap();
                v.as_object()
                    .is_none_or(|o| o.keys().all(|k| known.contains_key(k)))
            }
            "properties" => want
                .as_object()
                .unwrap()
                .iter()
                .all(|(f, sub)| v.get(f).is_none_or(|x| fits(sub, x))),
            "items" => v.as_array().is_none_or(|a| a.iter().all(|x| fits(want, x))),
            other => panic!("the test does not know the schema keyword {other}"),
        })
    }

    #[test]
    fn the_parser_and_the_published_schema_agree() {
        let schema: Value = serde_json::from_str(include_str!("../../words.schema.json")).unwrap();
        let good = [
            r#"{"term":"Glen"}"#,
            r#"{"term":"Smitner","said":["smit ner"],"note":"the studio"}"#,
            r#"{"term":"NixOS","said":[]}"#,
        ];
        let bad = [
            r#"{}"#,
            r#"{"term":""}"#,
            r#"{"term":" ","said":["x"]}"#,
            r#"{"term":5}"#,
            r#"{"trem":"x"}"#,
            r#"{"term":"x","extra":1}"#,
            r#"{"term":"x","said":"smit ner"}"#,
            r#"{"term":"x","said":[1]}"#,
            r#"{"term":"x","note":3}"#,
            r#"["x"]"#,
        ];
        for (lines, ok) in [(good.as_slice(), true), (bad.as_slice(), false)] {
            for line in lines {
                let by_schema = fits(&schema, &serde_json::from_str(line).unwrap());
                let (words, _) = parse(line, true);
                assert_eq!(by_schema, ok, "the schema on {line}");
                assert_eq!(!words.is_empty(), ok, "the parser on {line}");
            }
        }
    }
}
