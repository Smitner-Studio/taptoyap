//! The words: the names and terms a yap must spell right, one JSON object per line in
//! `words.jsonl` beside `config.toml` (schema: `words.schema.json`, kept in step with `Word` by a
//! test). The file is read here and nowhere else, when the config loads (at start and on every
//! reload), and rides on `Config::words`; an old `[words]` table is moved into it (`migrate`).
//!
//! A word does two things. It is vocabulary for the models: `term` goes into the speech model's prompt
//! (`prompt`) or to Cohere (`leant`), `term` plus `said` into the tidy-up's instruction (`spelled`), and what its guard lets a
//! model put right. And it is a replacement: whichever engine read the yap, a whole word that stands
//! under `said` is written as its `term` (`Spelling`), while `typing.fix_names` is on. Only `said` replaces, and only what it spells.

use crate::config::Config;
use crate::transcribe;
use std::path::{Path, PathBuf};
pub use taptoyap_ears::words::{LEANT_TERMS, PROMPT_TERMS, Spelling, Word, parse, prompt};

/// The file's name, in the directory of `config.toml`.
pub const FILE: &str = "words.jsonl";

/// The words file beside the config file at `config_path`.
pub fn path_beside(config_path: &Path) -> PathBuf {
    config_path.with_file_name(FILE)
}

/// The words in `path` and a reason for each line skipped (`line N: <what is wrong>`; an
/// unreadable file is one reason and no words). No file is no words. `fix`: see `parse`.
pub fn load(path: &Path, fix: bool) -> (Vec<Word>, Vec<String>) {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, fix),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (vec![], vec![]),
        Err(e) => (vec![], vec![format!("the file cannot be read: {e}")]),
    }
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
    let mut have: Vec<String> = load(path, false).0.into_iter().map(|w| w.term).collect();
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
    let told = transcribe::told(cfg).len();
    let read = match transcribe::untold(cfg) {
        Some(engine) => format!("{engine}, the speech engine in use, is told none of them"),
        None => format!(
            "the speech model reads the first {} (file order), the other {} reach only the tidy-up",
            told,
            n - told
        ),
    };
    let tidy = if cfg.tidy.on {
        "The tidy-up is on: it is told every term and every `said`."
    } else {
        "The tidy-up is off: until it is turned on, it reads no term and no `said`."
    };
    let fix = if cfg.typing.fix_names {
        "on, each is put right wherever it stands as a whole word"
    } else {
        "off (`typing.fix_names`), they replace nothing"
    };
    let said: usize = cfg.words.iter().map(|w| w.said.len()).sum();
    let skipped = match cfg.words_skipped.as_slice() {
        [] => String::new(),
        [first, ..] => format!("\nSkipped: {} (first: {first})", cfg.words_skipped.len()),
    };
    format!(
        "Words file: {}\n{n} words: {read}.\n{tidy}\n\
         {said} wrong spellings under `said`: \"Write names right\" is {fix}.{skipped}\n\n{}\n",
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
    use crate::config::EngineKind;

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
                "\nSkipped: 1 (first: line 7: unknown field \"trem\")\n\n## Tell your agent"
            ),
            "{out}"
        );
        assert!(!out.contains("## Install on NixOS"), "{out}");
        assert!(
            out.contains("\n0 wrong spellings under `said`: \"Write names right\" is off"),
            "{out}"
        );
        let mut fixing = config_with(3, false, &[]);
        fixing.typing.fix_names = true;
        let fixes = report(file, &fixing);
        assert!(
            fixes.contains("under `said`: \"Write names right\" is on"),
            "{fixes}"
        );
        let on = report(file, &config_with(3, true, &[]));
        assert!(
            on.contains("3 words: the speech model reads the first 3 (file order), the other 0"),
            "{on}"
        );
        assert!(
            on.contains("The tidy-up is on:") && !on.contains("Skipped:"),
            "{on}"
        );
        for (engine, name) in [
            (EngineKind::Parakeet, "Parakeet"),
            (EngineKind::Cohere, "Cohere"),
        ] {
            let mut cfg = config_with(3, false, &[]);
            cfg.engine.name = engine;
            let told = format!("{name}, the speech engine in use, is told none");
            let out = report(file, &cfg);
            assert!(out.contains(&told) && !out.contains("past the first 60"));
            cfg.typing.fix_names = true;
            let all = "3 words: the speech model reads the first 3 (file order), the other 0";
            let cohere = engine == EngineKind::Cohere;
            assert_eq!(report(file, &cfg).contains(all), cohere);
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
            "`fix_names = true`",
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
        let half = dir.join("half"); // ends in half a letter
        std::fs::write(&half, b"{\"term\":\"Glen\"}\n{\"term\":\"Dvo\xC5").unwrap();
        for path in [dir.join(FILE), half] {
            let (words, skipped) = load(&path, false);
            assert!(words.is_empty());
            assert_eq!(skipped.len(), 1, "{skipped:?}");
            assert!(
                skipped[0].starts_with("the file cannot be read"),
                "{skipped:?}"
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_file_is_no_words_and_a_file_is_read_whole() {
        let dir = std::env::temp_dir().join(format!("tty-words-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = path_beside(&dir.join("config.toml"));
        assert!(load(&path, false).0.is_empty());
        std::fs::write(&path, "{\"term\":\"Glen\"}\n").unwrap();
        assert_eq!(load(&path, false).0, [Word::new("Glen")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_tidy_line_has_what_a_word_sounds_like() {
        let mut w = Word::new("Smitner");
        assert_eq!(spelled(&w), "Smitner");
        w.said = vec!["smit ner".into(), "smitner".into()];
        assert_eq!(spelled(&w), "Smitner (sounds like: smit ner, smitner)");
    }
}
