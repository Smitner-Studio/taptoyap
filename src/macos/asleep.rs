//! Whether an earbud's tap can start a yap, for the menu bar to say when it cannot. An earbud whose
//! microphone an app has open is in a call, and macOS gives its tap to that call as a mute; and one
//! that is connected while the sound goes elsewhere has a tap that does nothing. With no earbud
//! connected there is no tap to speak of, and nothing is said. This only watches and shows.
//!
//! It asks once a second, and only while the answer can show. Listening instead would take
//! listeners on every process that uses sound, added and dropped as they come and go.

use super::microphone::{bluetooth, ids, one, text};
use super::{bundled, menu_bar, trusted};
use crate::config::Config;
use crate::event::{Bus, Event, State};
use dispatch2::DispatchQueue;
use objc2_core_audio::{
    AudioObjectID, kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreams,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    kAudioProcessPropertyDevices, kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID,
};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(1);

/// Why the tap is asleep.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asleep {
    /// This app has the earbud's microphone.
    Call(String),
    /// An earbud is connected, and the sound goes elsewhere.
    Elsewhere,
}

/// Why, and whether the double tap of Command is switched on.
static ASLEEP: Mutex<Option<(Asleep, bool)>> = Mutex::new(None);

/// Why the tap is asleep and what works still, as the menu's lines; none while it is awake or
/// switched off.
pub fn why() -> Vec<String> {
    let told = ASLEEP
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    told.map_or_else(Vec::new, |(asleep, double)| {
        lines(&asleep, double && trusted(false))
    })
}

fn lines(asleep: &Asleep, double: bool) -> Vec<String> {
    let why = match asleep {
        Asleep::Call(app) => format!("{app} uses your earbud's microphone, so its tap goes there."),
        Asleep::Elsewhere => "Your sound is not on an earbud, so the tap is asleep.".into(),
    };
    let still = double.then(|| "Two taps on Command still start a yap.".into());
    [why].into_iter().chain(still).collect()
}

/// Called once at start of `taptoyap run`: keep `why`, and the icon with it, on what macOS says.
pub fn watch(cfg: &Config, bus: &Bus) {
    // The earbud tap runs in the app bundle only.
    if !bundled() {
        return;
    }
    let events = bus.subscribe();
    let (mut state, mut shows) = (State::Idle, shown(cfg));
    let mut double = cfg.trigger.super_double_tap;
    std::thread::spawn(move || {
        let mut looked: Option<Instant> = None;
        loop {
            let on = shows && state != State::Off;
            // A yap has the icon to itself, so the look waits until it is over.
            let looks = on && state != State::Listening;
            if !on {
                tell(None);
            } else if looks && looked.is_none_or(|at| at.elapsed() >= EVERY) {
                looked = Some(Instant::now());
                tell(look().map(|why| (why, double)));
            }
            let event = if looks {
                let since = looked.map_or(EVERY, |at| at.elapsed());
                events.recv_timeout(EVERY.saturating_sub(since))
            } else {
                events.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match event {
                Ok(Event::State(s)) => state = s,
                Ok(Event::Config(cfg)) => {
                    (shows, double) = (shown(&cfg), cfg.trigger.super_double_tap);
                }
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

fn shown(cfg: &Config) -> bool {
    cfg.trigger.bluetooth_tap && cfg.ui.tray
}

fn tell(asleep: Option<(Asleep, bool)>) {
    let mut told = ASLEEP.lock().unwrap_or_else(PoisonError::into_inner);
    if *told != asleep {
        *told = asleep;
        DispatchQueue::main().exec_async(menu_bar::refresh);
    }
}

fn look() -> Option<Asleep> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let output = one(system, kAudioHardwarePropertyDefaultOutputDevice).filter(|&d| bluetooth(d));
    let sound = output.map(|d| text(d, kAudioDevicePropertyDeviceUID).unwrap_or_default());
    let recorders = sound.as_ref().map(|_| recorders()).unwrap_or_default();
    let connected = sound.is_some() || connected();
    judge(sound.as_deref(), connected, &recorders)
}

/// Whether a Bluetooth device that can play is connected: only then does CoreAudio list it.
fn connected() -> bool {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let (streams, output) = (kAudioDevicePropertyStreams, kAudioObjectPropertyScopeOutput);
    ids(
        system,
        kAudioHardwarePropertyDevices,
        kAudioObjectPropertyScopeGlobal,
    )
    .into_iter()
    .any(|device| bluetooth(device) && !ids(device, streams, output).is_empty())
}

/// The other processes that record now: each one's program and the UIDs of the devices it records
/// from. Asking opens no microphone and needs no permission.
fn recorders() -> Vec<(String, Vec<String>)> {
    let (system, global) = (
        kAudioObjectSystemObject as AudioObjectID,
        kAudioObjectPropertyScopeGlobal,
    );
    ids(system, kAudioHardwarePropertyProcessObjectList, global)
        .into_iter()
        .filter(|&process| one(process, kAudioProcessPropertyIsRunningInput) == Some(1))
        .filter_map(|process| {
            let pid = one(process, kAudioProcessPropertyPID)?;
            if pid == std::process::id() {
                return None;
            }
            let input = kAudioObjectPropertyScopeInput;
            let devices = ids(process, kAudioProcessPropertyDevices, input)
                .into_iter()
                .filter_map(|device| text(device, kAudioDevicePropertyDeviceUID))
                .collect();
            Some((program(pid)?, devices))
        })
        .collect()
}

/// The path of the program that `pid` runs.
fn program(pid: u32) -> Option<String> {
    let mut path = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `path` has room for the length it is said to have.
    let len =
        unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    (len > 0).then(|| String::from_utf8_lossy(&path[..len as usize]).into_owned())
}

/// Why the tap is asleep, from the UID of the Bluetooth device that sound goes to, if it goes to
/// one, whether such a device is `connected` at all, and who records from what.
fn judge(
    sound: Option<&str>,
    connected: bool,
    recorders: &[(String, Vec<String>)],
) -> Option<Asleep> {
    let Some(sound) = sound else {
        return connected.then_some(Asleep::Elsewhere);
    };
    recorders
        .iter()
        .filter(|(_, devices)| devices.iter().any(|uid| earbud(uid) == earbud(sound)))
        .find_map(|(program, _)| app(program))
        .map(|app| Asleep::Call(app.into()))
}

/// The earbud a device belongs to: its microphone and its sound are two devices, with the UIDs
/// `<address>:input` and `<address>:output`.
fn earbud(uid: &str) -> &str {
    uid.strip_suffix(":input")
        .or_else(|| uid.strip_suffix(":output"))
        .unwrap_or(uid)
}

/// The parts of macOS that record for an app and do not say which: a web page's calls in Safari,
/// and FaceTime's.
const FOR_AN_APP: [&str; 2] = ["com.apple.WebKit.GPU", "avconferenced"];

/// The app that a program belongs to, by its path: the outermost bundle, so a helper goes by the
/// name of the app it helps. None for macOS's own listeners, such as the one for "Hey Siri".
fn app(program: &str) -> Option<&str> {
    let file = program.rsplit('/').next().filter(|f| !f.is_empty())?;
    if FOR_AN_APP.contains(&file) {
        return Some("Another app");
    }
    if program.contains("/System/Library/") || program.starts_with("/usr/libexec/") {
        return None;
    }
    let bundle = program.split('/').find_map(|p| p.strip_suffix(".app"));
    bundle.or(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISCORD: &str = "/Applications/Discord.app/Contents/Frameworks/Discord Helper (Renderer).app/Contents/MacOS/Discord Helper (Renderer)";
    const SIRI: &str = "/System/Library/PrivateFrameworks/CoreSpeech.framework/corespeechd";

    fn from(program: &str, devices: &[&str]) -> (String, Vec<String>) {
        let devices = devices.iter().map(|d| d.to_string()).collect();
        (program.into(), devices)
    }

    #[test]
    fn a_helper_goes_by_its_app_and_no_name_is_a_path() {
        let named = [
            (DISCORD, "Discord"),
            (
                "/Applications/zoom.us.app/Contents/MacOS/zoom.us",
                "zoom.us",
            ),
            (
                "/System/Applications/VoiceMemos.app/Contents/MacOS/VoiceMemos",
                "VoiceMemos",
            ),
            ("/opt/homebrew/bin/sox", "sox"),
            ("/usr/libexec/avconferenced", "Another app"),
            (
                "/System/Volumes/Preboot/Cryptexes/OS/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU",
                "Another app",
            ),
        ];
        for (program, name) in named {
            assert_eq!(app(program), Some(name));
        }
    }

    #[test]
    fn macos_listening_for_itself_is_no_app() {
        for program in [
            SIRI,
            "/System/Library/CoreServices/Siri.app/Contents/MacOS/Siri",
            "/usr/libexec/audiomxd",
            "",
        ] {
            assert_eq!(app(program), None);
        }
    }

    #[test]
    fn the_tap_sleeps_while_an_app_records_from_the_earbud_that_plays() {
        let sound = Some("00-00-5E:output");
        let call = Some(Asleep::Call("Discord".into()));
        assert_eq!(
            judge(sound, true, &[from(DISCORD, &["00-00-5E:input"])]),
            call
        );
        // Some earbuds may be one device, and an app may record from several.
        let several = [from(DISCORD, &["BuiltIn", "00-00-5E:output"])];
        assert_eq!(judge(sound, true, &several), call);
        let siri_first = [
            from(SIRI, &["00-00-5E:input"]),
            from(DISCORD, &["00-00-5E:input"]),
        ];
        assert_eq!(judge(sound, true, &siri_first), call);
    }

    #[test]
    fn the_tap_is_awake_while_nobody_records_from_the_earbud() {
        let sound = Some("00-00-5E:output");
        assert_eq!(judge(sound, true, &[]), None);
        assert_eq!(judge(sound, true, &[from(SIRI, &["00-00-5E:input"])]), None);
        let elsewhere = [from(DISCORD, &["BuiltIn", "00-00-5F:input"])];
        assert_eq!(judge(sound, true, &elsewhere), None);
        assert_eq!(judge(sound, true, &[from(DISCORD, &[])]), None);
    }

    #[test]
    fn sound_elsewhere_puts_the_tap_to_sleep_only_while_an_earbud_is_connected() {
        for recorders in [vec![], vec![from(DISCORD, &["00-00-5E:input"])]] {
            assert_eq!(judge(None, true, &recorders), Some(Asleep::Elsewhere));
            assert_eq!(judge(None, false, &recorders), None);
        }
        assert_eq!(judge(Some("00-00-5E:output"), true, &[]), None);
    }

    #[test]
    fn the_menu_says_it_in_plain_words() {
        let call = "Discord uses your earbud's microphone, so its tap goes there.";
        let elsewhere = "Your sound is not on an earbud, so the tap is asleep.";
        let still = "Two taps on Command still start a yap.";
        for (asleep, why) in [
            (Asleep::Call("Discord".into()), call),
            (Asleep::Elsewhere, elsewhere),
        ] {
            assert_eq!(lines(&asleep, true), [why, still]);
            assert_eq!(lines(&asleep, false), [why]);
        }
    }

    #[test]
    fn it_shows_only_while_the_switch_and_the_icon_are_on() {
        let mut cfg = Config::default();
        for (tap, tray) in [(false, false), (false, true), (true, false), (true, true)] {
            (cfg.trigger.bluetooth_tap, cfg.ui.tray) = (tap, tray);
            assert_eq!(shown(&cfg), tap && tray);
        }
    }

    #[test]
    fn a_process_is_known_by_its_program() {
        let own = std::env::current_exe().unwrap();
        let path = program(std::process::id()).unwrap();
        assert_eq!(std::path::Path::new(&path).file_name(), own.file_name());
        // Whoever records on this machine now, if anyone does.
        assert!(recorders().iter().all(|(p, _)| p.starts_with('/')));
        if let Some(Asleep::Call(app)) = look() {
            assert!(!app.contains('/'));
        }
    }
}
