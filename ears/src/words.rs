//! The names and terms a yap must spell right, one JSON object per line (schema: `words.schema.json`, kept in
//! step with `Word` by a test). Where they are kept is the app's concern.

use serde::Deserialize;

/// How many terms the speech model is told. Whisper keeps the last 223 tokens of a longer prompt;
/// sixty everyday names and tools came to 225, so the cap does not make the prompt fit, and
/// `prompt` puts the terms the person ordered first where the cut reaches last.
pub const PROMPT_TERMS: usize = 60;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    /// The word as it is written.
    pub term: String,
    /// How the speech model wrongly writes the word, for the tidy-up to put right; the speech model
    /// is never told it.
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
/// ignored; an unknown field, a wrong type, a missing or empty `term` skips the line.
pub fn parse(text: &str) -> (Vec<Word>, Vec<String>) {
    let (mut words, mut errors) = (vec![], vec![]);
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
            Ok(w) if w.term.is_empty() => errors.push(format!("line {}: term is empty", i + 1)),
            Ok(w) => words.push(w),
            Err(e) => {
                // serde's own text names the field in backticks and may end with a column.
                let e = e.to_string();
                let what = e.split(" at line ").next().unwrap_or(&e).replace('`', "\"");
                errors.push(format!("line {}: {what}", i + 1));
            }
        }
    }
    (words, errors)
}

/// The terms as a sentence for a speech model to expect, the first `PROMPT_TERMS` in file order: a
/// bare comma-joined vocabulary came back without punctuation and once lost a phrase. They are
/// written last first: a prompt too long for the model is cut at its start (Whisper keeps its last
/// 223 tokens, and sixty terms of a few tokens each can pass that), so the first terms of the
/// file, the most needed, are the last to go.
pub fn prompt(words: &[Word]) -> Option<String> {
    let mut terms: Vec<_> = words
        .iter()
        .take(PROMPT_TERMS)
        .map(|w| w.term.as_str())
        .collect();
    terms.reverse();
    (!terms.is_empty()).then(|| format!("Names used: {}.", terms.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn a_bad_line_is_skipped_with_its_line_and_field_and_the_rest_load() {
        let text = "{\"term\":\"Glen\"}\n\n{\"term\":\"Smitner\",\"said\":[\"smit ner\"],\"note\":\"studio\"}\n\
                    {\"trem\":\"x\"}\nnot json\n{\"said\":[\"y\"]}\n{\"term\":\"\"}\n{\"term\":\"Linda\"}\n";
        let (words, errors) = parse(text);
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
            "minLength" => v
                .as_str()
                .is_none_or(|s| s.chars().count() >= want.as_u64().unwrap() as usize),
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
                let (words, _) = parse(line);
                assert_eq!(by_schema, ok, "the schema on {line}");
                assert_eq!(!words.is_empty(), ok, "the parser on {line}");
            }
        }
    }
}
