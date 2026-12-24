//! The words: the names and terms a yap must spell right, one JSON object per line in
//! `words.jsonl` beside `config.toml` (schema: `words.schema.json`, kept in step with `Word` by a
//! test). The file is read here and nowhere else, when the config loads (at start and on every
//! reload), and rides on `Config::words`; an old `[words]` table is moved into it (`migrate`). A word reaches the models as vocabulary, never as a
//! replacement: `term` goes into the speech model's prompt (`prompt`), `term` plus `said` into the
//! tidy-up's instruction (`spelled`), and what the tidy-up's guard lets a model put right.

use crate::config::{Config, EngineKind};
use serde::Deserialize;
use std::path::{Path, PathBuf};

/// The file's name, in the directory of `config.toml`.
pub const FILE: &str = "words.jsonl";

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

/// The words file beside the config file at `config_path`.
pub fn path_beside(config_path: &Path) -> PathBuf {
    config_path.with_file_name(FILE)
}

/// The words in `path` and a reason for each line skipped (`line N: <what is wrong>`; an
/// unreadable file is one reason and no words). No file is no words.
pub fn load(path: &Path) -> (Vec<Word>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (vec![], vec![]),
        Err(e) => (vec![], vec![format!("the file cannot be read: {e}")]),
    }
}

/// The words in `path`; every line skipped is said on stderr, naming the file.
pub fn read(path: &Path) -> Vec<Word> {
    let (words, skipped) = load(path);
    for e in skipped {
        eprintln!("taptoyap: words file {}, {e}", path.display());
    }
    words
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

/// Move the terms of an old `[words]` table (`studio`, and the lines of `file` that can be read)
/// into the words file at `path`: each term not already there is appended, once. Returns how many.
pub fn migrate(path: &Path, old: &toml::Value) -> crate::Result<usize> {
    let io = |e: std::io::Error| crate::Error::new(format!("{}: {e}", path.display()));
    let listed = old
        .get("studio")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten();
    let mut terms: Vec<String> = listed
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    if let Some(file) = old.get("file").and_then(|v| v.as_str()) {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let lines = text.lines().filter(|l| !l.trim_start().starts_with('#'));
        terms.extend(lines.map(str::to_string));
    }
    let mut have: Vec<String> = read(path).into_iter().map(|w| w.term).collect();
    let mut add = String::new();
    for term in terms.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !have.iter().any(|h| h == term) {
            have.push(term.to_string());
            add += &format!("{}\n", serde_json::json!({ "term": term }));
        }
    }
    if add.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(io)?;
    let kept = std::fs::read_to_string(path).unwrap_or_default();
    let gap = if kept.is_empty() || kept.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::write(path, format!("{kept}{gap}{add}")).map_err(io)?;
    Ok(add.lines().count())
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

/// One word for the tidy-up's instruction: the term, and how it sounds when that is known.
pub fn spelled(word: &Word) -> String {
    if word.said.is_empty() {
        word.term.clone()
    } else {
        format!("{} (sounds like: {})", word.term, word.said.join(", "))
    }
}

/// The README's "Tell your agent" and "Teach it your words" sections, which `taptoyap words`
/// prints: the one prompt and the file's reference, so the README and the binary cannot drift.
pub fn teach_text() -> &'static str {
    let readme = include_str!("../../README.md");
    let from = readme
        .find("## Tell your agent")
        .expect("the README has the prompt");
    let teach = readme
        .find("## Teach it your words")
        .expect("the README has the section");
    let rest = &readme[teach..];
    readme[from..teach + rest[3..].find("\n## ").map_or(rest.len(), |n| n + 3)].trim_end()
}

/// What `taptoyap words` prints: where the words file is, how many words it holds and how many of
/// them reach each model, and the lines skipped, then the README's prompt and reference for an agent:
/// all it needs to check its own work in one command.
pub fn report(words_file: &Path, cfg: &Config) -> String {
    let n = cfg.words.len();
    let untold = |engine| format!("{engine}, the speech engine in use, is told none of them");
    let read = match cfg.engine.name {
        EngineKind::Parakeet => untold("Parakeet"),
        EngineKind::Cohere => untold("Cohere"),
        _ => format!(
            "the speech model reads the first {} (file order), the other {} reach only the tidy-up",
            n.min(PROMPT_TERMS),
            n.saturating_sub(PROMPT_TERMS)
        ),
    };
    let tidy = if cfg.tidy.on {
        "The tidy-up is on: it is told every term and every `said`."
    } else {
        "The tidy-up is off: until it is turned on, words past the first 60 and every `said` do nothing."
    };
    let skipped = match cfg.words_skipped.as_slice() {
        [] => String::new(),
        [first, ..] => format!(
            "\nSkipped lines: {} (first: {first})",
            cfg.words_skipped.len()
        ),
    };
    format!(
        "Words file: {}\n{n} words: {read}.\n{tidy}{skipped}\n\n{}\n",
        words_file.display(),
        teach_text()
    )
}

/// `text` on one line. A transcription server joins its segments with newlines and a chat model
/// may break lines, and a newline typed into a chat box or a terminal sends what is there.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

    fn config_with(n: usize, tidy: bool, skipped: &[&str]) -> Config {
        Config {
            words: (0..n).map(|i| Word::new(&format!("w{i}"))).collect(),
            words_skipped: skipped.iter().map(|s| s.to_string()).collect(),
            tidy: crate::config::TidyConfig {
                on: tidy,
                ..Default::default()
            },
            ..Config::default()
        }
    }

    #[test]
    fn the_report_says_what_each_model_reads_whether_the_tidy_up_is_on_and_the_lines_skipped() {
        let file = Path::new("/c/words.jsonl");
        let out = report(
            file,
            &config_with(113, false, &["line 7: unknown field \"trem\""]),
        );
        assert!(
            out.starts_with(
                "Words file: /c/words.jsonl\n\
                 113 words: the speech model reads the first 60 (file order), the other 53 \
                 reach only the tidy-up.\n\
                 The tidy-up is off:"
            ),
            "{out}"
        );
        assert!(
            out.contains(
                "\nSkipped lines: 1 (first: line 7: unknown field \"trem\")\n\n## Tell your agent"
            ),
            "{out}"
        );
        assert!(!out.contains("## Install on NixOS"), "{out}");
        let on = report(file, &config_with(3, true, &[]));
        assert!(
            on.contains("3 words: the speech model reads the first 3 (file order), the other 0"),
            "{on}"
        );
        assert!(
            on.contains("The tidy-up is on:") && !on.contains("Skipped lines"),
            "{on}"
        );
        for (engine, name) in [
            (EngineKind::Parakeet, "Parakeet"),
            (EngineKind::Cohere, "Cohere"),
        ] {
            let mut cfg = config_with(3, false, &[]);
            cfg.engine.name = engine;
            let told = format!("{name}, the speech engine in use, is told none");
            assert!(report(file, &cfg).contains(&told));
        }
    }

    #[test]
    fn the_teach_text_stands_alone_for_an_agent_that_has_only_the_binary() {
        let text = teach_text();
        // No link to a file the person does not have, and the one-shot steps, the limit and the
        // reload check are all in it.
        assert!(
            !text.contains("](") && !text.contains("words.schema.json"),
            "{text}"
        );
        for must in [
            "## Tell your agent",
            "I type it, never you",
            "Before anything is sent or published",
            "The welcome offers the earbud tap",
            "add, never rewrite",
            "anything private",
            "first 60",
            "`taptoyap reload`",
            "skipped=0",
            "proven",
            "## Teach it your words",
            "`said`",
        ] {
            assert!(text.contains(must), "{must}: {text}");
        }
        // What `taptoyap words` prints holds the README's own prompt, to the letter.
        let readme = include_str!("../../README.md");
        let from = readme.find("```text\n").unwrap();
        let prompt = &readme[from..from + readme[from + 3..].find("```").unwrap() + 6];
        assert!(prompt.contains("Install Tap to Yap by the README"));
        let printed = report(Path::new("/c/words.jsonl"), &Config::default());
        assert!(printed.contains(prompt), "{printed}");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_one_reason_and_no_words() {
        let dir = std::env::temp_dir().join(format!("tty-unreadable-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(FILE)).unwrap(); // a directory where the file should be
        let (words, skipped) = load(&dir.join(FILE));
        assert!(words.is_empty());
        assert_eq!(skipped.len(), 1, "{skipped:?}");
        assert!(
            skipped[0].starts_with("the file cannot be read"),
            "{skipped:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_file_is_no_words_and_a_file_is_read_whole() {
        let dir = std::env::temp_dir().join(format!("tty-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = path_beside(&dir.join("config.toml"));
        assert!(read(&path).is_empty());
        std::fs::write(&path, "{\"term\":\"Glen\"}\n").unwrap();
        assert_eq!(read(&path), [Word::new("Glen")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_prompt_has_the_first_sixty_terms_and_the_tidy_line_has_what_it_sounds_like() {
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
        let mut w = Word::new("Smitner");
        assert_eq!(spelled(&w), "Smitner");
        w.said = vec!["smit ner".into(), "smitner".into()];
        assert_eq!(spelled(&w), "Smitner (sounds like: smit ner, smitner)");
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
