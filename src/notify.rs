//! Notifications of the Linux desktop's own, where the pop-up cannot tell: for an app that cannot start,
//! since there is none yet and what the launcher starts has no terminal, and for a failed yap on GNOME,
//! where the pop-up would take the keyboard. A desktop without a notification service shows
//! nothing; the terminal and the log have the reason either way.

use crate::Error;
use ashpd::zbus::{Connection, Variant, block_on};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::channel;
use std::time::Duration;

/// How long the leaving app waits for the desktop to take it.
const WITHIN: Duration = Duration::from_secs(2);
/// The service manager starts a failed app again at once, over and over: the same reason within this
/// long of the last time is not told again.
const AGAIN: Duration = Duration::from_secs(10);

pub fn start_failed(why: &Error) {
    let text = says(why);
    let told = crate::control::runtime_dir()
        .is_some_and(|dir| told(&Path::new(&dir).join("taptoyap.failed"), &text));
    if told {
        return;
    }
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(block_on(notify("Tap to Yap is not running", &text))));
    if let Ok(Err(e)) = rx.recv_timeout(WITHIN) {
        eprintln!("taptoyap: no notification: {e}");
    }
}

/// Why a yap failed. It returns at once.
pub fn tell(say: &str) {
    let say = say.to_string();
    std::thread::spawn(move || {
        if let Err(e) = block_on(notify("Tap to Yap", &say)) {
            eprintln!("taptoyap: no notification: {e}");
        }
    });
}

/// The plain sentence, and under it the exact reason, which a start from the launcher logs nowhere.
fn says(why: &Error) -> String {
    match why.plain() {
        plain if plain == why.0 => plain.into(),
        plain => format!("{plain}\n{why}"),
    }
}

/// Whether `file` says that this was told just now; it says so from here on.
fn told(file: &Path, text: &str) -> bool {
    let age = std::fs::metadata(file).and_then(|m| m.modified());
    let fresh = age.is_ok_and(|at| at.elapsed().is_ok_and(|age| age < AGAIN));
    let same = std::fs::read_to_string(file).is_ok_and(|before| before == text);
    let _ = std::fs::write(file, text);
    fresh && same
}

async fn notify(title: &str, text: &str) -> ashpd::zbus::Result<()> {
    const NAME: &str = "org.freedesktop.Notifications";
    // The app, nothing to replace, its icon, title, text, no buttons, no hints, the desktop's own time.
    let (buttons, hints) = (Vec::<&str>::new(), HashMap::<&str, Variant<'_>>::new());
    let body = (
        "Tap to Yap",
        0u32,
        "taptoyap",
        title,
        text,
        buttons,
        hints,
        -1i32,
    );
    Connection::session()
        .await?
        .call_method(
            Some(NAME),
            "/org/freedesktop/Notifications",
            Some(NAME),
            "Notify",
            &body,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_the_plain_sentence_and_the_exact_reason_once() {
        let exact = Error::new("engine: /models/whisper.gguf: gone");
        assert_eq!(says(&exact), "engine: /models/whisper.gguf: gone");
        assert_eq!(
            says(&exact.say("The speech model is missing or changed")),
            "The speech model is missing or changed\nengine: /models/whisper.gguf: gone"
        );
    }

    #[test]
    fn a_service_that_restarts_tells_a_reason_once_and_a_new_one_at_once() {
        let file = std::env::temp_dir().join(format!("taptoyap-failed-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(!told(&file, "one"));
        assert!(told(&file, "one"));
        assert!(!told(&file, "another"));
        let old = std::time::SystemTime::now() - 2 * AGAIN;
        let opened = std::fs::File::options().write(true).open(&file).unwrap();
        opened.set_modified(old).unwrap();
        assert!(
            !told(&file, "another"),
            "a person who tries again later is told"
        );
        std::fs::remove_file(&file).unwrap();
    }
}
