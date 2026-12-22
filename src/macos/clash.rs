//! The macOS features that answer the same double tap of Command: Dictation, and Siri or Type to
//! Siri. Their shortcuts are read, never changed, and the person is told once.
//!
//! Where macOS 27 keeps them: `AppleSymbolicHotKeys` holds Dictation's shortcut as 164 and Siri's
//! as 176. No 164 is no Command shortcut. No 176 is Siri's default, which is two taps of either
//! Command key for the Siri of Apple Intelligence (the first time, macOS asks whether to turn that
//! on) and never two taps for the older Siri; `SiriAvailability` says which one runs.

use super::notice;
use serde_json::Value;
use std::path::Path;
use std::process::Command;

/// Tell the person what else answers the double tap, unless they were told the same before.
pub fn tell() {
    let keys = read("com.apple.symbolichotkeys", "AppleSymbolicHotKeys");
    let siri = read("com.apple.assistant.backedup", "SiriAvailability");
    let Some((title, text)) = says(keys.as_ref(), siri.as_ref()) else {
        return;
    };
    eprintln!("taptoyap: {title}. {text}");
    notice::once("told", &title, &text);
}

/// One entry of a preferences file: null where the person never changed the file's settings, none
/// where it could not be read.
fn read(domain: &str, entry: &str) -> Option<Value> {
    let home = std::env::var_os("HOME")?;
    let file = Path::new(&home).join(format!("Library/Preferences/{domain}.plist"));
    if !file.try_exists().ok()? {
        return Some(Value::Null);
    }
    let out = Command::new("/usr/bin/plutil")
        .args(["-extract", entry, "json", "-o", "-"])
        .arg(file)
        .output()
        .ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

/// The title and text to show, or none when nothing else is known to answer the double tap.
fn says(keys: Option<&Value>, siri: Option<&Value>) -> Option<(String, String)> {
    let (who, turn_off) = match (dictation(keys?), siri_taps(keys?, siri)) {
        (true, true) => ("Dictation and Siri", format!("{DICTATION}\n{SIRI}")),
        (true, false) => ("Dictation", DICTATION.into()),
        (false, true) => ("Siri", SIRI.into()),
        (false, false) => return None,
    };
    Some((
        format!("Two taps of Command also bring up Apple's {who}"),
        format!(
            "The same two taps start Tap to Yap, so each time both would answer. To stop that, \
             open System Settings and pick another shortcut here:\n\n{turn_off}"
        ),
    ))
}

const DICTATION: &str = "Keyboard > Dictation > Shortcut";
const SIRI: &str = "Siri (or Apple Intelligence & Siri) > Keyboard shortcut";

fn dictation(keys: &Value) -> bool {
    let key = &keys["164"];
    on(key) && key["value"]["type"] == "modifier" && command(&key["value"]["parameters"][0])
}

fn siri_taps(keys: &Value, siri: Option<&Value>) -> bool {
    // 4 and 5 are the two kinds of Siri that come with Apple Intelligence.
    let mode = siri.and_then(|siri| siri["desiredOrchestrationMode"].as_u64());
    if !matches!(mode, Some(4 | 5)) {
        return false;
    }
    let key = &keys["176"];
    let (pressed, modifiers) = (
        &key["value"]["parameters"][1],
        &key["value"]["parameters"][2],
    );
    // 54 and 55 are the Command keys themselves; any other key is a shortcut like Command+K.
    key.is_null()
        || on(key)
            && key["value"]["type"] == "SAE1.0"
            && matches!(pressed.as_u64(), Some(54 | 55))
            && command(modifiers)
}

fn on(key: &Value) -> bool {
    key["enabled"] == true || key["enabled"] == 1
}

/// Whether the modifier bits hold Command.
fn command(modifiers: &Value) -> bool {
    modifiers.as_u64().is_some_and(|bits| bits & 0x10_0000 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Dictation on two taps of the left Command key.
    const DICTATION_TAPS: &str = r#"{"enabled":true,"value":{"type":"modifier","parameters":[1048584,18446744073708503031]}}"#;
    /// Siri on two taps of either Command key.
    const SIRI_TAPS: &str =
        r#"{"enabled":true,"value":{"type":"SAE1.0","parameters":[32,55,1048600]}}"#;
    const SIRI_OFF: &str = r#"{"enabled":false,"value":{"type":"SAE1.0"}}"#;

    /// The title shown for these shortcuts, with Siri in this mode.
    fn title(dictation: &str, siri: &str, mode: u64) -> Option<String> {
        let mut keys = json!({});
        for (id, key) in [("164", dictation), ("176", siri)] {
            if !key.is_empty() {
                keys[id] = serde_json::from_str(key).unwrap();
            }
        }
        let siri = json!({ "desiredOrchestrationMode": mode });
        says(Some(&keys), Some(&siri)).map(|(title, _)| title)
    }

    fn told(who: &str) -> Option<String> {
        Some(format!("Two taps of Command also bring up Apple's {who}"))
    }

    #[test]
    fn it_names_what_answers_the_double_tap_and_nothing_else() {
        assert_eq!(title("", SIRI_OFF, 5), None);
        assert_eq!(title(DICTATION_TAPS, SIRI_OFF, 5), told("Dictation"));
        assert_eq!(title("", SIRI_TAPS, 5), told("Siri"));
        let both = title(DICTATION_TAPS, SIRI_TAPS, 5);
        assert_eq!(both, told("Dictation and Siri"));
        let off = DICTATION_TAPS.replace("true", "false");
        assert_eq!(title(&off, SIRI_OFF, 5), None);
        let control = DICTATION_TAPS.replace("1048584", "262145");
        assert_eq!(title(&control, SIRI_OFF, 5), None);
        let command_k = SIRI_TAPS.replace("55", "40");
        assert_eq!(title("", &command_k, 5), None);
    }

    #[test]
    fn a_shortcut_never_set_is_siris_default() {
        assert_eq!(title("", "", 4), told("Siri"));
        assert_eq!(title("", "", 5), told("Siri"));
        // The older Siri, and Siri turned off.
        assert_eq!(title("", "", 1), None);
        assert_eq!(title("", "", 0), None);
    }

    #[test]
    fn what_it_cannot_read_it_does_not_guess() {
        let odd = r#"{"enabled":"perhaps","value":{"type":"new","parameters":"?"}}"#;
        assert_eq!(title(odd, odd, 5), None);
        assert_eq!(title(odd, "", 9), None);
        assert_eq!(says(None, None), None);
        assert_eq!(says(Some(&json!({})), None), None);
    }
}
