//! The microphone on Linux: the default PipeWire (or PulseAudio) source, through `pw-cat`.

use super::{CHUNK, Capture, CaptureGuard, f32_samples};
use crate::core::AudioTx;
use crate::{Error, Result};
use std::io::Read;
use std::process::{Child, Command, Stdio};

/// `pw-cat --record` as a child process, raw f32 on its stdout. PipeWire does the resampling to
/// 16 kHz mono and picks the default source, which is the earbud while one is connected. The
/// package puts `pw-cat` on the PATH; no audio crate is linked.
pub struct Microphone {
    /// A source name or serial (`audio.source`); unset is the system default.
    pub source: Option<String>,
}

struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl CaptureGuard for KillOnDrop {}

impl Capture for Microphone {
    fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        let mut cmd = Command::new("pw-cat");
        cmd.args(["--record", "--raw", "--rate", "16000", "--channels", "1"])
            .args(["--format", "f32", "--latency", "20ms"]);
        if let Some(source) = &self.source {
            cmd.args(["--target", source]);
        }
        let mut child = cmd
            .arg("-")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(cannot_run)?;
        let mut out = child.stdout.take().expect("stdout is piped");
        std::thread::spawn(move || {
            let mut bytes = [0u8; CHUNK * 4];
            // An earbud switching to call mode delivers digital silence before real audio: it
            // is dropped, so the core hears nothing until the device really captures.
            let mut live = false;
            while out.read_exact(&mut bytes).is_ok() {
                let chunk = f32_samples(&bytes);
                live = live || chunk.iter().any(|s| *s != 0.0);
                if live && !tx.send(chunk) {
                    return;
                }
            }
            // The guard's kill also lands here; the core ignores a failure of an ended yap.
            tx.fail(
                Error::new("the microphone stream ended (is PipeWire running?)")
                    .say("Microphone stopped: is PipeWire on?"),
            );
        });
        Ok(Box::new(KillOnDrop(child)))
    }
}

fn cannot_run(e: std::io::Error) -> Error {
    let error = Error::new(format!("capture: cannot run pw-cat: {e}"));
    match e.kind() {
        std::io::ErrorKind::NotFound => error.say("No pw-cat: install PipeWire's tools"),
        _ => error,
    }
}

/// The capture sources PipeWire offers, as (name, description): the name is what `audio.source`
/// holds and `pw-cat --target` takes. Empty when `pw-dump` is missing or PipeWire is not running.
pub fn sources() -> Vec<(String, String)> {
    let dump = Command::new("pw-dump").stderr(Stdio::null()).output();
    dump.map(|out| parse_sources(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

fn parse_sources(dump: &str) -> Vec<(String, String)> {
    let Ok(serde_json::Value::Array(objects)) = serde_json::from_str(dump) else {
        return Vec::new();
    };
    objects
        .iter()
        .filter_map(|o| {
            let props = o.pointer("/info/props")?;
            let text = |key: &str| props.get(key)?.as_str().map(String::from);
            (text("media.class")? == "Audio/Source").then_some(())?;
            let name = text("node.name")?;
            let description = text("node.description").unwrap_or_else(|| name.clone());
            Some((name, description))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_pw_cat_is_named_to_the_person_and_exact_in_the_log() {
        let missing = Command::new("taptoyap-no-such-program").spawn();
        let e = cannot_run(missing.unwrap_err());
        assert_eq!(e.plain(), "No pw-cat: install PipeWire's tools");
        assert!(e.0.starts_with("capture: cannot run pw-cat: "), "{e}");
    }

    #[test]
    fn sources_are_the_audio_source_nodes_and_nothing_else() {
        let dump = r#"[
          {"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Source","node.name":"alsa_input.usb","node.description":"USB Mic"}}},
          {"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Sink","node.name":"alsa_output.hdmi"}}},
          {"type":"PipeWire:Interface:Node","info":{"props":{"media.class":"Audio/Source","node.name":"bare"}}},
          {"type":"PipeWire:Interface:Core","info":{}}
        ]"#;
        assert_eq!(
            parse_sources(dump),
            [
                ("alsa_input.usb".to_string(), "USB Mic".to_string()),
                ("bare".to_string(), "bare".to_string())
            ]
        );
        assert!(parse_sources("not json").is_empty());
    }
}
