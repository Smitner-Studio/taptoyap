//! Messages in a window of macOS's own, for a person who opened the app from Finder and sees no
//! terminal. The window waits for its OK by itself, even after the app has ended.

use crate::config::{self, Config};
use crate::control::Command;
use crate::core::Handle;
use crate::{Error, Result};
use objc2_core_foundation::{
    CFOptionFlags, CFString, CFUserNotification, kCFUserNotificationAlternateResponse,
    kCFUserNotificationNoteAlertLevel,
};
use std::path::{Path, PathBuf};

/// The app could not start, which nothing else would show.
pub fn start_failed(why: &Error) {
    show("Tap to Yap did not start", &format!("{why}\n\n{REBUILD}"));
}

const REBUILD: &str = "If a file of the app is missing or was changed, install it again: see \
                       \"On a Mac\" in the README.";

// The whole welcome. "Not now" is the default button: Return, pressed while typing, changes nothing.
const READY: &str = "Tap to Yap is ready";
const WELCOME: &str = "Tap the Command key twice, talk, and tap it once to stop. Your words are typed \
                       where the cursor is.\n\nAirPods in? One tap on an earbud can do it too. While \
                       that is on, the tap no longer pauses your music, and the keyboard's play key \
                       starts a yap as well. We have tried it with AirPods Pro; others may work.\n\nTo \
                       change this later, or to quit, click the lemon in the menu bar.";
const TURN_ON: &str = "Turn on the earbud tap";
const NOT_NOW: &str = "Not now";

/// How to use it, the first time everything a yap needs is allowed, with the offer of the earbud tap
/// unless that is `on`. It returns at once; a yes lands in the config file, as from the settings window,
/// which keeps no comments in it.
pub fn welcome(handle: &Handle, on: bool) {
    if on {
        return once("welcomed", READY, WELCOME);
    }
    let Some(seen) = unseen("welcomed", READY) else {
        return;
    };
    let handle = handle.clone();
    std::thread::spawn(move || {
        // Remembered before the answer: a window still open when the app ends is not shown again.
        remember(&seen, READY);
        match ask(READY, WELCOME, TURN_ON, NOT_NOW) {
            Some(true) => match config::path().and_then(|path| turn_on(&path)) {
                Ok(()) => handle.post(Command::Reload),
                Err(e) => {
                    show("The earbud tap is still off", &e.to_string());
                }
            },
            Some(false) => {}
            None => {
                let _ = std::fs::remove_file(&seen);
            }
        }
    });
}

fn turn_on(path: &Path) -> Result<()> {
    let mut cfg = Config::load(path)?;
    cfg.trigger.bluetooth_tap = true;
    cfg.save(path)
}

/// Show this unless the person saw the same title before, which the file `seen` beside the config
/// remembers.
pub fn once(seen: &str, title: &str, text: &str) {
    if let Some(seen) = unseen(seen, title)
        && show(title, text)
    {
        remember(&seen, title);
    }
}

/// The file that remembers `title`, unless it already does.
fn unseen(seen: &str, title: &str) -> Option<PathBuf> {
    let seen = config::path().ok()?.with_file_name(seen);
    let before = std::fs::read_to_string(&seen);
    (!before.is_ok_and(|before| before == title)).then_some(seen)
}

fn remember(seen: &Path, title: &str) {
    if let Some(dir) = seen.parent()
        && let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(seen, title))
    {
        eprintln!("taptoyap: {}: {e}", seen.display());
    }
}

/// Ask, and wait for the answer: whether it was `yes`, or none if macOS did not show it. `no` is the
/// default button.
fn ask(title: &str, text: &str, yes: &str, no: &str) -> Option<bool> {
    let [title, text, yes, no] = [title, text, yes, no].map(CFString::from_str);
    let mut answer: CFOptionFlags = 0;
    // SAFETY: the strings live through the call, which writes one number; what is `None` may be null.
    let failed = unsafe {
        CFUserNotification::display_alert(
            0.0,
            kCFUserNotificationNoteAlertLevel,
            None,
            None,
            None,
            Some(&title),
            Some(&text),
            Some(&no),
            Some(&yes),
            None,
            &mut answer,
        )
    };
    (failed == 0).then(|| agreed(answer))
}

/// The two lowest bits name the button.
fn agreed(answer: CFOptionFlags) -> bool {
    answer & 3 == kCFUserNotificationAlternateResponse
}

/// Whether macOS took it; it returns at once.
fn show(title: &str, text: &str) -> bool {
    let failed = CFUserNotification::display_notice(
        0.0,
        kCFUserNotificationNoteAlertLevel,
        None,
        None,
        None,
        Some(&CFString::from_str(title)),
        Some(&CFString::from_str(text)),
        None,
    );
    failed == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_yes_button_is_a_yes() {
        // 0 is the default button, 2 a third one, 3 a window that went away.
        assert_eq!([0, 1, 2, 3].map(agreed), [false, true, false, false]);
    }

    #[test]
    fn a_yes_turns_the_earbud_tap_on_and_leaves_the_other_settings() {
        let dir = std::env::temp_dir().join(format!("taptoyap-welcome-{}", std::process::id()));
        let path = dir.join("config.toml");
        turn_on(&path).unwrap();
        assert!(Config::load(&path).unwrap().trigger.bluetooth_tap);
        std::fs::write(&path, "[sounds]\nclicks = false\n").unwrap();
        turn_on(&path).unwrap();
        let cfg = Config::load(&path).unwrap();
        assert!(cfg.trigger.bluetooth_tap && !cfg.sounds.clicks);
        std::fs::write(&path, "no config").unwrap();
        assert!(turn_on(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "no config");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
