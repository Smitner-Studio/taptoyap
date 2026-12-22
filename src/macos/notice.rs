//! Messages in a window of macOS's own, for a person who opened the app from Finder and sees no
//! terminal. The window waits for its OK by itself, even after the app has ended.

use crate::Error;
use objc2_core_foundation::{CFString, CFUserNotification, kCFUserNotificationNoteAlertLevel};

/// The app could not start, which nothing else would show.
pub fn start_failed(why: &Error) {
    show("Tap to Yap did not start", &format!("{why}\n\n{REBUILD}"));
}

const REBUILD: &str = "The app needs the folder it was built in. If that was moved or deleted, build \
                       it again: see \"On a Mac\" in the README.";

/// How to use it, the first time everything a yap needs is allowed.
pub fn welcome() {
    once("welcomed", "Tap to Yap is ready", WELCOME);
}

const WELCOME: &str = "Tap the Command key twice, talk, and tap it once to stop. Your words are typed \
                       where the cursor is.\n\nTo change the settings, switch it off or quit, click its \
                       icon in the menu bar.";

/// Show this unless the person saw the same title before, which the file `seen` beside the config
/// remembers.
pub fn once(seen: &str, title: &str, text: &str) {
    let Ok(seen) = crate::config::path().map(|config| config.with_file_name(seen)) else {
        return;
    };
    if std::fs::read_to_string(&seen).is_ok_and(|before| before == title) {
        return;
    }
    if show(title, text)
        && let Some(dir) = seen.parent()
        && let Err(e) = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&seen, title))
    {
        eprintln!("taptoyap: {}: {e}", seen.display());
    }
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
