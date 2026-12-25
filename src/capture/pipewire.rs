//! The microphone on Linux: the default PipeWire (or PulseAudio) source, through `pw-cat`.

use super::{CHUNK, Capture, CaptureGuard, f32_samples};
use crate::core::AudioTx;
use crate::{Error, Result, program};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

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
        let raw = wants_raw(Command::new("pw-cat"), &KNOWS_RAW);
        let mut child = record(Command::new("pw-cat"), raw, self.source.as_deref())
            .spawn()
            .map_err(cannot_run)?;
        let mut out = child.stdout.take().expect("stdout is piped");
        let err = child.stderr.take().expect("stderr is piped");
        let said = std::thread::spawn(move || reason(err));
        std::thread::spawn(move || {
            let mut bytes = [0u8; CHUNK * 4];
            let mut heard = false;
            // An earbud switching to call mode delivers digital silence before real audio: it
            // is dropped, so the core hears nothing until the device really captures.
            let mut live = false;
            while out.read_exact(&mut bytes).is_ok() {
                heard = true;
                let chunk = f32_samples(&bytes);
                live = live || chunk.iter().any(|s| *s != 0.0);
                if live && !tx.send(chunk) {
                    return;
                }
            }
            // The guard's kill also lands here; the core ignores a failure of an ended yap.
            tx.fail(ended(heard, &said.join().unwrap_or_default()));
        });
        Ok(Box::new(KillOnDrop(child)))
    }
}

/// Whether the `pw-cat` on the PATH has said that it knows `--raw`.
static KNOWS_RAW: AtomicBool = AtomicBool::new(false);

/// Ask it before the first yap, which would wait for the answer: a program's first start can take half a second.
pub(super) fn ask() {
    std::thread::spawn(|| wants_raw(Command::new("pw-cat"), &KNOWS_RAW));
}

/// Whether to give it `--raw`. One that knows it is asked no more. An older one is asked at every yap: a newer can take
/// its place while the app runs. Without an answer the option stays, for without it a newer one gives no raw sound.
fn wants_raw(pw_cat: Command, known: &AtomicBool) -> bool {
    if known.load(Ordering::Relaxed) {
        return true;
    }
    let told = knows_raw(pw_cat);
    if told == Some(true) {
        known.store(true, Ordering::Relaxed);
    }
    told != Some(false)
}

/// Whether this `pw-cat` knows `--raw`: its own help names it or does not. `None` if no help came in time.
fn knows_raw(mut pw_cat: Command) -> Option<bool> {
    let help = program::run(pw_cat.arg("--help"), None, true).ok()?;
    let help = help.ok.then_some(help.stdout)?;
    Some(String::from_utf8_lossy(&help).contains("--raw"))
}

/// The command that records. From PipeWire 1.4 on `-` is a sound file with a head, unless `--raw` is given; before, as
/// on Ubuntu 24.04, `-` is always raw sound and `--raw` is refused.
fn record(mut pw_cat: Command, raw: bool, source: Option<&str>) -> Command {
    pw_cat.arg("--record").args(raw.then_some("--raw"));
    pw_cat.args(["--rate", "16000", "--channels", "1"]);
    pw_cat.args(["--format", "f32", "--latency", "20ms"]);
    if let Some(source) = source {
        pw_cat.args(["--target", source]);
    }
    pw_cat.arg("-").stdin(Stdio::null());
    pw_cat.stdout(Stdio::piped()).stderr(Stdio::piped());
    pw_cat
}

/// The line of `pw-cat`'s stderr that says what is wrong: the first that it calls an error itself, or else the first that
/// is no log line of PipeWire's, which begin with a bracket. Behind an option it does not know comes its whole help.
/// All of it goes into our log as it comes.
fn reason(stderr: impl Read) -> String {
    let error = |line: &str| line.starts_with("error:");
    let mut said = String::new();
    let lines = BufReader::new(stderr).split(b'\n');
    for line in lines.map_while(std::result::Result::ok) {
        let line = String::from_utf8_lossy(&line).into_owned();
        // `eprintln` would end this thread where the log is gone, and `pw-cat` with it at its next line.
        let _ = writeln!(std::io::stderr(), "{line}");
        let first = said.is_empty() && !line.starts_with('[');
        if first || (error(&line) && !error(&said)) {
            said = line;
        }
    }
    said
}

/// Why no more sound comes, by that line (`said`). If no sound had come at all, the person gets what it means, or else
/// the line itself.
fn ended(heard: bool, said: &str) -> Error {
    let said = said.trim_start_matches("pw-cat: ");
    let error = Error::new(format!("the microphone stream ended: pw-cat: {said}"));
    match said {
        _ if heard => error.say("Microphone stopped: is PipeWire on?"),
        "" => error.say("pw-cat gave no sound and no reason"),
        s if s.contains("pw_context_connect") => error.say("PipeWire does not answer: is it on?"),
        s => error.say(format!("pw-cat: {s}")),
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
    let dump = program::run(&mut Command::new("pw-dump"), None, true);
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

    /// `pw-cat` before PipeWire 1.4, and since.
    const OLD: &str = r#"case " $* " in
        *" --help "*) echo "  -r, --record" ;;
        *" --raw "*) echo "$0: unrecognized option '--raw'" >&2; exit 1 ;;
        *) printf 'raw sound' ;;
    esac"#;
    const NEW: &str = r#"case " $* " in
        *" --help "*) echo "  -r, --record"; echo "  -a, --raw" ;;
        *" --raw "*) printf 'raw sound' ;;
        *) printf '.snd, a file with a head' ;;
    esac"#;

    fn pw_cat(script: &str) -> Command {
        let mut sh = Command::new("sh");
        sh.args(["-c", script, "pw-cat"]);
        sh
    }

    #[test]
    fn an_old_pw_cat_and_a_new_one_both_give_raw_sound() {
        for (script, knows) in [(OLD, false), (NEW, true)] {
            assert_eq!(knows_raw(pw_cat(script)), Some(knows), "{script}");
            let out = record(pw_cat(script), knows, None).output().unwrap();
            assert_eq!(out.stdout, b"raw sound", "{script}");
        }
        // What a new one is told has not changed.
        let told = record(Command::new("pw-cat"), true, Some("mic"));
        let told: Vec<_> = told.get_args().map(|arg| arg.to_str().unwrap()).collect();
        assert_eq!(
            told.join(" "),
            "--record --raw --rate 16000 --channels 1 --format f32 --latency 20ms --target mic -"
        );
    }

    #[test]
    fn a_pw_cat_without_an_answer_gets_the_option_and_one_that_knows_it_is_asked_no_more() {
        let known = AtomicBool::new(false);
        let raw = |script| wants_raw(pw_cat(script), &known);
        // One that hangs is an answer that does not come: it holds nobody longer than the time limit.
        for (script, given) in [
            ("exit 1", true),
            ("exec sleep 9", true),
            (OLD, false),
            (NEW, true),
        ] {
            assert_eq!(raw(script), given, "{script}");
        }
        assert!(raw(OLD), "asked again");
    }

    #[test]
    fn a_pw_cat_that_ends_at_once_says_why() {
        let refused = record(pw_cat(OLD), true, None).output().unwrap().stderr;
        let refused = String::from_utf8(refused).unwrap();
        let off = "[W] mod.rt | no RTKit\nerror: pw_context_connect() failed: Host is down\n";
        for (heard, stderr, plain) in [
            (
                false,
                refused.as_str(),
                "pw-cat: unrecognized option '--raw'",
            ),
            (false, off, "PipeWire does not answer: is it on?"),
            (false, "error: no room", "pw-cat: error: no room"),
            // Another's line before its own, as from a broken LD_PRELOAD.
            (
                false,
                "ERROR: ld.so: object\nerror: no room",
                "pw-cat: error: no room",
            ),
            (false, "[W] a warning", "pw-cat gave no sound and no reason"),
            (true, off, "Microphone stopped: is PipeWire on?"),
        ] {
            assert_eq!(ended(heard, &reason(stderr.as_bytes())).plain(), plain);
        }
        assert_eq!(
            ended(false, &reason(off.as_bytes())).0,
            "the microphone stream ended: pw-cat: error: pw_context_connect() failed: Host is down"
        );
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
