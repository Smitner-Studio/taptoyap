//! The config file, `$XDG_CONFIG_HOME/taptoyap/config.toml`: the one place every setting lives.
//!
//! Every first-release field is declared here, each with a default, so an absent or
//! empty file is a working config. Unknown fields are an error (a typo must not silently do
//! nothing). The file is read at start and again on `taptoyap reload`; whoever writes it (the
//! settings window) writes a temp file in the same directory and renames it over, so a reader
//! never sees half a file. The API key is never in this file: `endpoint`
//! names a file path (`key_file`), read on every call: an environment variable would reach every
//! child process (wl-copy, hyprctl).

use crate::words::{self, Word};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub engine: EngineConfig,
    pub audio: AudioConfig,
    pub typing: TypingConfig,
    pub sounds: SoundsConfig,
    pub trigger: TriggerConfig,
    pub ui: UiConfig,
    pub tidy: TidyConfig,
    pub endpoint: EndpointConfig,
    /// The words file's lines (`words.jsonl`), read by `load`; not part of config.toml.
    #[serde(skip)]
    pub words: Vec<Word>,
    /// Why each line of the words file was skipped (`line N: ...`), as `load` found it.
    #[serde(skip)]
    pub words_skipped: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    /// transcribe.cpp Parakeet on the CPU.
    Parakeet,
    /// transcribe.cpp Whisper large-v3-turbo on the GPU (Vulkan, CPU fallback), the default: it
    /// spelled better than Parakeet on the studio test set (word error 14% against 20%).
    Whisper,
    /// transcribe.cpp Cohere Transcribe 2.0 Nano on the GPU (CPU fallback), told which
    /// `Language` it hears. It takes no studio words.
    Cohere,
    /// An OpenAI-compatible transcription endpoint.
    Endpoint,
    /// Canned words, for tests and development.
    Stub,
}

/// The language spoken, for an engine that is told it: those measured with Cohere, no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    English,
    German,
}

/// Which voice engine runs. Models are pinned and fetched by Nix, never at run time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineConfig {
    pub name: EngineKind,
    /// The local engines: the path of a model file, overriding the Nix-pinned one (unset uses
    /// the packaged one). The endpoint engine: the server's speech model, else `endpoint.model`.
    pub model: Option<String>,
    /// The local engines: the sha256 of the file `model` names, when it is not a pinned model.
    pub model_sha256: Option<String>,
    /// Told to Cohere alone: Whisper and Parakeet work it out, a server is not told.
    pub language: Language,
    /// Cohere alone can: no "um" and few words said twice by accident, in the pop-up as in the text.
    pub leave_out_ums: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            name: EngineKind::Whisper,
            model: None,
            model_sha256: None,
            language: Language::English,
            leave_out_ums: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioConfig {
    /// Name of the capture source; unset is the default source.
    pub source: Option<String>,
    /// A yap ends after this many seconds without words: `quiet_end = 3` (the default), or
    /// `quiet_end = "off"` so a tap stops it. Before the first words it waits at least ten. A forgotten yap ends all the
    /// same: after ten minutes without words if this is off, and after an hour in all.
    pub quiet_end: QuietEnd,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig {
            source: None,
            quiet_end: QuietEnd::Secs(3.0),
        }
    }
}

/// Stop-on-quiet: seconds, or the word "off".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum QuietEnd {
    Secs(f32),
    Word(String),
}

impl QuietEnd {
    /// The quiet period that ends a yap; `None` when stop-on-quiet is off.
    pub fn secs(&self) -> Option<f32> {
        match self {
            QuietEnd::Secs(s) => Some(*s),
            QuietEnd::Word(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PasteKey {
    /// Ctrl+Shift+V in a terminal, Ctrl+V elsewhere.
    Auto,
    CtrlV,
    CtrlShiftV,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TypingConfig {
    pub paste_key: PasteKey,
    /// Words land only in the window the yap started in (where the compositor tells).
    pub only_start_window: bool,
    /// Window classes that are terminals as well as the built-in ones (matched without regard to
    /// case), for `paste_key = "auto"`: a terminal gets Ctrl+Shift+V.
    pub terminals: Vec<String>,
    /// Each wrong spelling under `said` in the words file is written as its `term` (`words::Spelling`).
    /// Off, only the tidy-up is told them.
    pub fix_names: bool,
}

impl Default for TypingConfig {
    fn default() -> Self {
        TypingConfig {
            paste_key: PasteKey::Auto,
            only_start_window: true,
            terminals: Vec::new(),
            fix_names: false,
        }
    }
}

/// The three quiet clicks: listening started, done, problem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoundsConfig {
    pub clicks: bool,
}

impl Default for SoundsConfig {
    fn default() -> Self {
        SoundsConfig { clicks: true }
    }
}

/// The earbud tap and the Super double-tap; a bind that runs `taptoyap toggle` needs no setting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TriggerConfig {
    /// A play/pause tap from a Bluetooth device toggles the yap. On macOS the keyboard's play key
    /// cannot be told from it, so there it is off until chosen.
    pub bluetooth_tap: bool,
    /// A double tap of the Super key toggles the yap (through the compositor binds).
    pub super_double_tap: bool,
}

impl Default for TriggerConfig {
    fn default() -> Self {
        TriggerConfig {
            bluetooth_tap: cfg!(not(target_os = "macos")),
            super_double_tap: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PopupStyle {
    Full,
    Minimal,
}

/// Pop-up, tray and settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    pub popup: PopupStyle,
    /// The figure that 0.2.0 and before showed. Read and kept, so that an old file loads and that
    /// version still finds its own; nothing here uses it.
    pub persona: Option<String>,
    pub tray: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        UiConfig {
            popup: PopupStyle::Full,
            persona: None,
            tray: true,
        }
    }
}

/// The tidy-up of the whole yap through the endpoint, when the yap ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct TidyConfig {
    /// Needs `endpoint.url` and `endpoint.model`.
    pub on: bool,
    /// Instruction for the tidy-up; unset uses the built-in one.
    pub prompt: Option<String>,
}

/// An OpenAI-compatible endpoint, for tidy-up and for the endpoint engine.
/// The key is referenced, never stored: the path of a file that holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EndpointConfig {
    pub url: Option<String>,
    pub model: Option<String>,
    pub key_file: Option<PathBuf>,
    pub timeout_secs: u32,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        EndpointConfig {
            url: None,
            model: None,
            key_file: None,
            timeout_secs: 10,
        }
    }
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Config> {
        let table: toml::Table =
            toml::from_str(text).map_err(|e| Error::new(format!("config: {e}")))?;
        if table.contains_key("post") {
            return Err(Error::new(
                "config: [post] is gone: use [tidy], and `on` for `tidy`",
            ));
        }
        if table
            .get("endpoint")
            .and_then(|e| e.get("prompt"))
            .is_some()
        {
            return Err(Error::new(
                "config: endpoint.prompt is gone: use tidy.prompt",
            ));
        }
        let cfg: Config = table
            .try_into()
            .map_err(|e| Error::new(format!("config: {e}")))?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// A missing file is the default config; an unreadable or invalid one is an error. The words
    /// come from the file beside it. A `[words]` table, which an earlier settings window wrote,
    /// is moved into that file and out of this one (`words::migrate`), so no version leaves
    /// words behind.
    pub fn load(path: &Path) -> Result<Config> {
        let at = |e: &dyn std::fmt::Display| Error::new(format!("{}: {e}", path.display()));
        let cfg = match std::fs::read_to_string(path) {
            Ok(text) => {
                let (rest, old) = without_words_table(&text);
                let mut cfg = Config::from_toml(&rest).map_err(|e| at(&e))?;
                take_marks(&text, &mut cfg.engine);
                if let Some(old) = old {
                    // A failed write must not stop the app: [words] stays in the file and the
                    // next load tries again, and the migration is safe to repeat.
                    match words::migrate(&words::path_beside(path), &old)
                        .and_then(|moved| cfg.save(path).map(|()| moved))
                    {
                        Ok(moved) => eprintln!(
                            "taptoyap: moved {moved} words from [words] in {} into {}",
                            path.display(),
                            words::FILE
                        ),
                        Err(e) => eprintln!(
                            "taptoyap: could not move [words] into {}: {e}; going on without them",
                            words::FILE
                        ),
                    }
                }
                cfg
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(at(&e)),
        };
        let file = words::path_beside(path);
        let (words, words_skipped) = words::load(&file, cfg.typing.fix_names);
        if !words_skipped.is_empty() {
            // Not why: a reason can quote what stands in the file, and the log holds nobody's words.
            eprintln!(
                "taptoyap: words file {}: skipped={}, `taptoyap reload` says the first and why",
                file.display(),
                words_skipped.len()
            );
        }
        Ok(Config {
            words,
            words_skipped,
            ..cfg
        })
    }

    /// Write the file: validate first, then write a temp file in the same directory, sync it and
    /// rename it over the target, so a reader never sees half a file and an invalid config never
    /// reaches disk. Only values that differ from the defaults are written, so a default that
    /// changes (or a key that is removed) later reaches a user who never chose it. The file is
    /// rewritten whole: comments and key order are not kept, the old file's mode is, and a
    /// symlinked `config.toml` is replaced by a regular file.
    ///
    /// Tap to Yap 0.2.0 does not start with an engine or a key it does not know, so Cohere is
    /// written as a comment, `ENGINE_MARK`, which 0.2.0 skips and its next save drops. So is German,
    /// `LANGUAGE_MARK`, whichever engine is chosen: no row shows it while the engine is not told it.
    /// `UMS_MARK` likewise, and as the last: older versions look for theirs in the first two lines.
    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let ser = |e: toml::ser::Error| Error::new(format!("config: {e}"));
        let mark = self.engine.name == EngineKind::Cohere && self.engine.model.is_none();
        let mut plain = self.clone();
        if mark {
            plain.engine.name = EngineConfig::default().name;
        }
        plain.engine.language = Language::default();
        plain.engine.leave_out_ums = false;
        let mut table = toml::Table::try_from(&plain).map_err(ser)?;
        prune(
            &mut table,
            &toml::Table::try_from(Config::default()).map_err(ser)?,
        );
        let mut text = toml::to_string_pretty(&table).map_err(ser)?;
        if self.engine.leave_out_ums {
            text.insert_str(0, UMS_MARK);
        }
        if self.engine.language == Language::German {
            text.insert_str(0, LANGUAGE_MARK);
        }
        if mark {
            text.insert_str(0, ENGINE_MARK);
        }
        let io = |e: std::io::Error| Error::new(format!("{}: {}", path.display(), e));
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(io)?;
        let tmp = path.with_extension("toml.tmp");
        let write = || -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            if let Ok(old) = std::fs::metadata(path) {
                file.set_permissions(old.permissions())?;
            }
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&tmp, path)
        };
        write().map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            io(e)
        })
    }

    /// Whether the words are canned ones, for tests and development; so is the sound then.
    pub fn canned(&self) -> bool {
        self.engine.name == EngineKind::Stub
    }

    /// Where a yap's sound goes when a server reads it: the server's name or address, without the
    /// port. `None` while the reading is done on this computer.
    pub fn voice_goes_to(&self) -> Option<&str> {
        let server = self.endpoint.url.as_deref().map(host);
        server.filter(|_| self.engine.name == EngineKind::Endpoint)
    }

    /// The words whose `said` is replaced: none while the switch is off.
    pub fn fixed(&self) -> &[Word] {
        if self.typing.fix_names {
            &self.words
        } else {
            &[]
        }
    }

    /// Where a yap's words go to be tidied, likewise.
    pub fn words_go_to(&self) -> Option<&str> {
        self.endpoint
            .url
            .as_deref()
            .map(host)
            .filter(|_| self.tidy.on)
    }

    pub fn validate(&self) -> Result<()> {
        let a = &self.audio;
        match &a.quiet_end {
            QuietEnd::Secs(s) if s.is_finite() && *s > 0.0 => {}
            QuietEnd::Word(w) if w == "off" => {}
            _ => {
                return Err(Error::new(
                    "config: audio.quiet_end must be seconds above 0 or \"off\"",
                ));
            }
        }
        let e = &self.endpoint;
        if e.timeout_secs == 0 {
            return Err(Error::new("config: endpoint.timeout_secs must be above 0"));
        }
        if self.tidy.on && (e.url.is_none() || e.model.is_none()) {
            return Err(Error::new(
                "config: tidy.on needs endpoint.url and endpoint.model",
            ));
        }
        if self.engine.name == EngineKind::Endpoint
            && (e.url.is_none() || (self.engine.model.is_none() && e.model.is_none()))
        {
            return Err(Error::new(
                "config: the endpoint engine needs endpoint.url and engine.model or endpoint.model",
            ));
        }
        if e.url.as_ref().is_some_and(|u| !u.starts_with("http://")) {
            return Err(Error::new(
                "config: endpoint.url must start with http:// (this build has no TLS)",
            ));
        }
        if e.url.as_ref().is_some_and(|u| u.contains(['?', '#', '@'])) {
            return Err(Error::new(
                "config: endpoint.url takes no '?', '#' or '@' (no query, fragment or login)",
            ));
        }
        Ok(())
    }
}

const ENGINE_MARK: &str = "# Speech engine: cohere (Tap to Yap reads this line; 0.2.0, which does \
not know this engine, skips it)\n";

const LANGUAGE_MARK: &str = "# Spoken language: german (Tap to Yap reads this line; older versions, which do \
not know this setting, skip it)\n";

const UMS_MARK: &str = "# Leave out ums: on (Tap to Yap reads this line; older versions, which do \
not know this setting, skip it)\n";

/// Take what `save` put into comments, the file's first lines. What the file itself sets goes first: a name or
/// a model before the engine, a language before the language.
fn take_marks(text: &str, engine: &mut EngineConfig) {
    let set = |key| {
        toml::from_str::<toml::Table>(text)
            .is_ok_and(|t| t.get("engine").and_then(|e| e.get(key)).is_some())
    };
    let marked = |mark: &str| text.lines().take(3).any(|line| line.starts_with(mark));
    if marked("# Speech engine: cohere ") && !set("name") && !set("model") {
        engine.name = EngineKind::Cohere;
    }
    if marked("# Spoken language: german ") && !set("language") {
        engine.language = Language::German;
    }
    if marked("# Leave out ums: on ") && !set("leave_out_ums") {
        engine.leave_out_ums = true;
    }
}

/// Remove every entry of `table` that equals the same entry of `defaults`, and the tables that
/// end up empty.
fn prune(table: &mut toml::Table, defaults: &toml::Table) {
    table.retain(|key, value| match (value, defaults.get(key)) {
        (toml::Value::Table(t), Some(toml::Value::Table(d))) => {
            prune(t, d);
            !t.is_empty()
        }
        (v, Some(d)) => v != d,
        _ => true,
    });
}

/// `text` without its `[words]` table, and that table. Text that is not TOML is left for
/// `from_toml` to refuse.
fn without_words_table(text: &str) -> (String, Option<toml::Value>) {
    let Ok(mut table) = toml::from_str::<toml::Table>(text) else {
        return (text.into(), None);
    };
    match (table.remove("words"), toml::to_string(&table)) {
        (Some(old), Ok(rest)) => (rest, Some(old)),
        _ => (text.into(), None),
    }
}

/// `$XDG_CONFIG_HOME/taptoyap/config.toml`, else `$HOME/.config/taptoyap/config.toml`.
pub fn path_from(xdg_config_home: Option<OsString>, home: Option<OsString>) -> Result<PathBuf> {
    let base = match (xdg_config_home, home) {
        (Some(x), _) if !x.is_empty() => PathBuf::from(x),
        (_, Some(h)) if !h.is_empty() => PathBuf::from(h).join(".config"),
        _ => return Err(Error::new("neither XDG_CONFIG_HOME nor HOME is set")),
    };
    Ok(base.join("taptoyap").join("config.toml"))
}

pub fn path() -> Result<PathBuf> {
    path_from(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
    )
}

/// The name or address in an `http://` address, without the port.
fn host(url: &str) -> &str {
    let rest = url.strip_prefix("http://").unwrap_or(url);
    let host = rest.split('/').next().unwrap_or(rest);
    match host.rfind(':') {
        // The colons of a bare IPv6 address are in brackets.
        Some(at) if !host.ends_with(']') => &host[..at],
        _ => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_voice_goes_to_the_server_only_while_the_engine_is_one() {
        let of = |engine: &str, url: &str| {
            let text = format!(
                "[engine]\nname = \"{engine}\"\n[endpoint]\nmodel = \"m\"\nurl = \"{url}\""
            );
            let cfg = Config::from_toml(&text).unwrap();
            cfg.voice_goes_to().map(String::from)
        };
        let url = "http://box.lan:8000/v1";
        assert_eq!(of("endpoint", url).as_deref(), Some("box.lan"));
        assert_eq!(
            of("endpoint", "http://[fd00::1]").as_deref(),
            Some("[fd00::1]")
        );
        assert_eq!(
            of("endpoint", "http://[fd00::1]:80").as_deref(),
            Some("[fd00::1]")
        );
        assert_eq!(
            of("whisper", url),
            None,
            "the tidy-up's server gets words, not sound"
        );
        let mut cfg = Config::from_toml(&format!(
            "[endpoint]\nmodel = \"m\"\nurl = \"{url}\"\n[tidy]\non = true"
        ))
        .unwrap();
        assert_eq!(
            (cfg.voice_goes_to(), cfg.words_go_to()),
            (None, Some("box.lan"))
        );
        cfg.tidy.on = false;
        assert_eq!(cfg.words_go_to(), None);
    }

    #[test]
    fn empty_file_is_the_defaults() {
        let cfg = Config::from_toml("").unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.engine.name, EngineKind::Whisper);
        assert_eq!(cfg.audio.quiet_end.secs(), Some(3.0));
        // macOS cannot tell an earbud's tap from the keyboard's play key, which is no trigger.
        assert_eq!(cfg.trigger.bluetooth_tap, cfg!(target_os = "linux"));
    }

    #[test]
    fn every_section_parses() {
        let cfg = Config::from_toml(
            r#"
            [engine]
            name = "whisper"
            [audio]
            quiet_end = 3.5
            [typing]
            paste_key = "ctrl-shift-v"
            terminals = ["studio.dropdown"]
            [ui]
            popup = "minimal"
            persona = "linda"
            [tidy]
            on = true
            prompt = "Tidy this."
            [endpoint]
            url = "http://localhost:8000/v1"
            model = "tidy"
            key_file = "/run/secrets/taptoyap-key"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.engine.name, EngineKind::Whisper);
        assert_eq!(cfg.audio.quiet_end.secs(), Some(3.5));
        assert_eq!(cfg.typing.paste_key, PasteKey::CtrlShiftV);
        assert_eq!(cfg.typing.terminals, ["studio.dropdown"]);
        // Nobody's old `said` begins to replace by itself.
        assert!(!cfg.typing.fix_names);
        assert_eq!(cfg.ui.popup, PopupStyle::Minimal);
        assert_eq!(cfg.ui.persona.as_deref(), Some("linda"));
        assert_eq!(
            cfg.endpoint.key_file,
            Some(PathBuf::from("/run/secrets/taptoyap-key"))
        );
        assert!(cfg.tidy.on);
        assert_eq!(cfg.tidy.prompt.as_deref(), Some("Tidy this."));
    }

    #[test]
    fn quiet_end_can_be_off() {
        let cfg = Config::from_toml("[audio]\nquiet_end = \"off\"").unwrap();
        assert_eq!(cfg.audio.quiet_end.secs(), None);
        let text = toml::to_string(&cfg).unwrap();
        assert_eq!(Config::from_toml(&text).unwrap(), cfg);
    }

    #[test]
    fn unknown_field_is_refused() {
        assert!(Config::from_toml("[audio]\nquiet_end_secs = 3").is_err());
        assert!(Config::from_toml("[endpoint]\nkey = \"sk-x\"").is_err());
    }

    #[test]
    fn bad_values_are_refused() {
        assert!(Config::from_toml("[audio]\nquiet_end = 0").is_err());
        assert!(Config::from_toml("[audio]\nquiet_end = \"never\"").is_err());
        assert!(Config::from_toml("[engine]\nname = \"vosk\"").is_err());
        // The key never rides in the environment (every child process would get it).
        assert!(Config::from_toml("[endpoint]\nkey_env = \"K\"").is_err());
    }

    #[test]
    fn an_unknown_language_is_refused_with_the_list_and_the_file_stays() {
        let dir = std::env::temp_dir().join(format!("taptoyap-language-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        let text = "[engine]\nlanguage = \"french\"\n";
        std::fs::write(&path, text).unwrap();
        let err = Config::load(&path).unwrap_err().to_string();
        for name in ["french", "english", "german"] {
            assert!(err.contains(name), "{err}");
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tidy_needs_an_endpoint() {
        assert!(Config::from_toml("[tidy]\non = true").is_err());
        let ok = "[tidy]\non = true\n[endpoint]\nurl = \"http://u\"\nmodel = \"m\"";
        assert!(Config::from_toml(ok).is_ok());
    }

    #[test]
    fn the_endpoint_engine_needs_a_speech_model_from_either_key() {
        let url = "[endpoint]\nurl = \"http://u\"\n";
        assert!(Config::from_toml(&format!("[engine]\nname = \"endpoint\"\n{url}")).is_err());
        let own = format!("[engine]\nname = \"endpoint\"\nmodel = \"s\"\n{url}");
        assert!(Config::from_toml(&own).is_ok());
        let shared = format!("[engine]\nname = \"endpoint\"\n{url}model = \"m\"\n");
        assert!(Config::from_toml(&shared).is_ok());
    }

    #[test]
    fn the_old_tidy_names_are_refused_and_name_their_new_place() {
        let e = Config::from_toml("[post]\ntidy = true").unwrap_err();
        assert!(e.to_string().contains("[tidy]"), "{e}");
        let e = Config::from_toml("[endpoint]\nprompt = \"x\"").unwrap_err();
        assert!(e.to_string().contains("tidy.prompt"), "{e}");
    }

    #[test]
    fn an_old_words_table_moves_into_words_jsonl_once_and_leaves_config_toml() {
        let dir = std::env::temp_dir().join(format!("taptoyap-oldwords-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, jsonl, list) = (
            dir.join("config.toml"),
            dir.join(words::FILE),
            dir.join("old.txt"),
        );
        let old = format!(
            "[typing]\npaste_key = \"ctrl-v\"\n[words]\nstudio = [\"Smitner\", \"Glen\"]\nfile = \"{}\"\n",
            list.display()
        );
        std::fs::write(&list, "# names\n Linda \nGlen\n").unwrap();
        // The file already holds Glen, without a final newline.
        std::fs::write(&jsonl, "{\"term\":\"Glen\"}").unwrap();
        for _ in 0..2 {
            std::fs::write(&path, &old).unwrap();
            let cfg = Config::load(&path).unwrap();
            let terms: Vec<_> = cfg.words.iter().map(|w| w.term.as_str()).collect();
            assert_eq!(terms, ["Glen", "Smitner", "Linda"]);
            assert_eq!(cfg.typing.paste_key, PasteKey::CtrlV);
            let kept = std::fs::read_to_string(&path).unwrap();
            assert!(!kept.contains("words") && kept.contains("ctrl-v"), "{kept}");
        }
        assert_eq!(std::fs::read_to_string(&jsonl).unwrap().lines().count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_old_words_table_that_cannot_be_moved_still_loads_and_stays_in_the_file() {
        let dir = std::env::temp_dir().join(format!("taptoyap-stuckwords-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(words::FILE)).unwrap();
        let path = dir.join("config.toml");
        let old = "[words]\nstudio = [\"Smitner\"]\n";
        std::fs::write(&path, old).unwrap();
        let cfg = Config::load(&path).unwrap();
        // The unreadable words file is said, once; the rest of the config is the defaults.
        assert_eq!(cfg.words_skipped.len(), 1, "{:?}", cfg.words_skipped);
        assert_eq!(
            Config {
                words_skipped: vec![],
                ..cfg
            },
            Config::default()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), old);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Off, the tidy-up is told every `said` there is, as in 0.3.0.
    #[test]
    fn a_clash_under_said_and_a_blank_term_matter_only_while_names_are_fixed() {
        let dir = std::env::temp_dir().join(format!("taptoyap-clash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let lines = "{\"term\":\"Quorvane\",\"said\":[\"corvane\"]}\n\
                     {\"term\":\"Zuriqua\",\"said\":[\"corvane\"]}\n{\"term\":\" \"}\n";
        std::fs::write(dir.join(words::FILE), lines).unwrap();
        for (on, want) in [(false, (3, 1, 0)), (true, (2, 0, 2))] {
            std::fs::write(&path, format!("[typing]\nfix_names = {on}\n")).unwrap();
            let cfg = Config::load(&path).unwrap();
            let said = cfg.words[1].said.len();
            assert_eq!((cfg.words.len(), said, cfg.words_skipped.len()), want);
            // Off, a save takes the line out: a version without the switch does not start with it.
            cfg.save(&path).unwrap();
            let saved = std::fs::read_to_string(&path).unwrap();
            assert_eq!(saved.contains("fix_names"), on, "{saved}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_reads_the_words_file_beside_it_and_save_never_writes_it() {
        let dir = std::env::temp_dir().join(format!("taptoyap-cfgwords-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(dir.join(words::FILE), "{\"term\":\"Glen\"}\n").unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.words, [Word::new("Glen")]);
        cfg.save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_endpoint_url_is_plain_http_without_query_fragment_or_login() {
        assert!(Config::from_toml("[endpoint]\nurl = \"https://x/v1\"").is_err());
        assert!(Config::from_toml("[endpoint]\nurl = \"http://x/v1\"").is_ok());
        for bad in ["http://u@x/v1", "http://x/v1?a=b", "http://x/v1#f"] {
            let t = format!("[endpoint]\nurl = \"{bad}\"");
            assert!(Config::from_toml(&t).is_err(), "{bad}");
        }
    }

    #[test]
    fn config_round_trips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string(&cfg).unwrap();
        assert_eq!(Config::from_toml(&text).unwrap(), cfg);
    }

    #[test]
    fn save_writes_only_what_differs_from_the_defaults() {
        let dir = std::env::temp_dir().join(format!("taptoyap-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        Config::default().save(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");

        let mut cfg = Config::default();
        cfg.engine.name = EngineKind::Parakeet;
        cfg.audio.quiet_end = QuietEnd::Word("off".into());
        cfg.typing.paste_key = PasteKey::CtrlV;
        cfg.sounds.clicks = false;
        cfg.trigger.bluetooth_tap ^= true;
        cfg.ui.popup = PopupStyle::Minimal;
        cfg.tidy.on = true;
        cfg.endpoint.url = Some("http://tidy-host:8000/v1".into());
        cfg.endpoint.model = Some("tidy".into());
        cfg.endpoint.key_file = Some("/run/keys/k".into());
        cfg.engine.model = Some("/models/m.gguf".into());
        cfg.engine.model_sha256 = Some("06fc".into());
        cfg.audio.source = Some("mic".into());
        cfg.typing.only_start_window = false;
        cfg.typing.fix_names = true;
        cfg.trigger.super_double_tap = false;
        cfg.ui.persona = Some("linda".into());
        cfg.ui.tray = false;
        cfg.endpoint.timeout_secs = 20;
        cfg.tidy.prompt = Some("Tidy this.".into());
        cfg.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(Config::from_toml(&text).unwrap(), cfg);
        assert!(!path.with_extension("toml.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What 0.2.0 needs to start after somebody tried the new engine here and went back.
    #[test]
    fn a_newer_engine_is_a_comment_to_0_2_0() {
        let dir = std::env::temp_dir().join(format!("taptoyap-engine-{}", std::process::id()));
        let path = dir.join("config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();
        let engine = || Config::load(&path).unwrap().engine.name;

        let mut cfg = Config::default();
        cfg.engine.name = EngineKind::Cohere;
        cfg.sounds.clicks = false;
        cfg.save(&path).unwrap();
        assert_eq!(read(), format!("{ENGINE_MARK}[sounds]\nclicks = false\n"));
        let plain = Config::from_toml(&read()).unwrap();
        assert_eq!(plain.engine, EngineConfig::default());
        assert_eq!(Config::load(&path).unwrap(), cfg);

        // The rewrite that moves an old [words] table out keeps the choice.
        let words = format!("{ENGINE_MARK}[words]\nstudio = [\"Glen\"]\n");
        std::fs::write(&path, words).unwrap();
        assert_eq!(engine(), EngineKind::Cohere);
        assert_eq!(read(), ENGINE_MARK);
        assert_eq!(engine(), EngineKind::Cohere);

        // An engine or a model that the file sets goes first.
        for (text, name) in [
            ("[engine]\nname = \"whisper\"\n", EngineKind::Whisper),
            ("[engine]\nmodel = \"/m/w.gguf\"\n", EngineKind::Whisper),
            ("[engine]\nname = \"parakeet\"\n", EngineKind::Parakeet),
        ] {
            std::fs::write(&path, format!("{ENGINE_MARK}{text}")).unwrap();
            assert_eq!(engine(), name, "{text}");
        }

        cfg.engine.name = EngineKind::Whisper;
        cfg.save(&path).unwrap();
        assert_eq!(read(), "[sounds]\nclicks = false\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// No row shows the language while Whisper is chosen, so an older version must not stumble over it.
    #[test]
    fn german_is_a_comment_to_older_versions_and_outlasts_a_turn_with_whisper() {
        let dir = std::env::temp_dir().join(format!("taptoyap-german-{}", std::process::id()));
        let path = dir.join("config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();

        let mut cfg = Config::default();
        cfg.engine.language = Language::German;
        cfg.sounds.clicks = false;
        for (name, engine) in [
            (EngineKind::Cohere, ENGINE_MARK),
            (EngineKind::Whisper, ""),
            (EngineKind::Cohere, ENGINE_MARK),
        ] {
            cfg.engine.name = name;
            cfg.save(&path).unwrap();
            let rest = "[sounds]\nclicks = false\n";
            assert_eq!(read(), format!("{engine}{LANGUAGE_MARK}{rest}"));
            cfg = Config::load(&path).unwrap();
            assert_eq!(cfg.engine.name, name);
            assert_eq!(cfg.engine.language, Language::German);
        }

        // Written by hand it works, goes before the comment, and becomes one at the next save.
        for (text, language) in [
            ("language = \"german\"", Language::German),
            ("language = \"english\"", Language::English),
        ] {
            std::fs::write(&path, format!("{LANGUAGE_MARK}[engine]\n{text}\n")).unwrap();
            assert_eq!(Config::load(&path).unwrap().engine.language, language);
            std::fs::write(&path, format!("[engine]\n{text}\n")).unwrap();
            let by_hand = Config::load(&path).unwrap();
            assert_eq!(by_hand.engine.language, language);
            by_hand.save(&path).unwrap();
            assert!(!read().contains("language ="), "{}", read());
            assert_eq!(Config::load(&path).unwrap(), by_hand);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An older version does not start with a key it does not know, and finds its own comments in the first two lines
    /// alone, the engine's in the very first.
    #[test]
    fn leaving_out_ums_is_a_comment_to_older_versions_below_the_two_they_read() {
        let dir = std::env::temp_dir().join(format!("taptoyap-ums-{}", std::process::id()));
        let path = dir.join("config.toml");
        let read = || std::fs::read_to_string(&path).unwrap();

        let mut cfg = Config::default();
        cfg.engine.name = EngineKind::Cohere;
        cfg.engine.language = Language::German;
        cfg.engine.leave_out_ums = true;
        cfg.sounds.clicks = false;
        cfg.save(&path).unwrap();
        let rest = "[sounds]\nclicks = false\n";
        let marks = format!("{ENGINE_MARK}{LANGUAGE_MARK}{UMS_MARK}");
        assert_eq!(read(), format!("{marks}{rest}"));
        assert_eq!(Config::load(&path).unwrap(), cfg);

        // Written by hand it works, goes before the comment, and becomes one at the next save.
        for (on, saved) in [(true, UMS_MARK), (false, "")] {
            let by_hand = format!("{UMS_MARK}[engine]\nleave_out_ums = {on}\n");
            std::fs::write(&path, by_hand).unwrap();
            let cfg = Config::load(&path).unwrap();
            assert_eq!(cfg.engine.leave_out_ums, on);
            cfg.save(&path).unwrap();
            assert_eq!(read(), saved);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn path_prefers_xdg_then_home() {
        let p = path_from(Some("/x".into()), Some("/h".into())).unwrap();
        assert_eq!(p, PathBuf::from("/x/taptoyap/config.toml"));
        let p = path_from(None, Some("/h".into())).unwrap();
        assert_eq!(p, PathBuf::from("/h/.config/taptoyap/config.toml"));
        assert!(path_from(None, None).is_err());
    }

    #[test]
    fn missing_file_is_the_defaults() {
        let p = Path::new("/nonexistent-taptoyap-dir/config.toml");
        assert_eq!(Config::load(p).unwrap(), Config::default());
    }
}
