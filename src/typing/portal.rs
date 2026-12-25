//! The paste key through the desktop's own remote-input permission (the xdg RemoteDesktop portal),
//! for a compositor with no virtual-keyboard protocol (GNOME, KDE). The person is asked once, at
//! the first start; the portal's restore token is kept in the state directory. With it a session
//! opens without a question, if we say who we are: the portal keeps it by the app's name, and else takes for one
//! what started us, a terminal today and the login tomorrow. GNOME shows an orange dot for as long as one is open, so there each
//! paste opens its own and closes it; KDE puts up a notification each time one opens, so there the
//! first is held for the run, as it is anywhere without a token (the person unticked "remember").
//!
//! A question waits on the person, so it is asked on a thread of its own. A yap that ends before
//! the answer, or after a no, keeps its words on the clipboard and says why.

use crate::wl::POPUP_HAS_KEYBOARD;
use crate::{Error, Result};
use ashpd::desktop::remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions};
use ashpd::desktop::{PersistMode, ResponseError, Session};
use ashpd::zbus::{Connection, Variant, block_on};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// A remembered permission is given back well within this, on a busy machine too; longer, and the
/// desktop is asking.
const SILENT: Duration = Duration::from_secs(5);

/// X11 keysyms, which the portal takes by name of the symbol, not by the layout's keycode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    Ctrl = 0xffe3,
    Shift = 0xffe1,
    V = 0x76,
}

/// The presses and releases of a chord, in the order a person's hands make them: modifiers down,
/// the key down and up, modifiers up in reverse.
pub(super) fn chord(mods: &[Key], key: Key) -> Vec<(Key, KeyState)> {
    let down = |k: &Key| (*k, KeyState::Pressed);
    let up = |k: &Key| (*k, KeyState::Released);
    mods.iter()
        .map(down)
        .chain([(key, KeyState::Pressed), (key, KeyState::Released)])
        .chain(mods.iter().rev().map(up))
        .collect()
}

/// A session that may type. `once`: it is closed after one paste.
struct Open {
    remote: RemoteDesktop,
    session: Session<RemoteDesktop>,
    once: bool,
}

/// Why there is no session.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shut {
    /// The person said no. It holds until the next start.
    No,
    Failed(String),
}

impl From<ashpd::Error> for Shut {
    fn from(e: ashpd::Error) -> Shut {
        match e {
            ashpd::Error::Response(ResponseError::Cancelled) => Shut::No,
            e => Shut::Failed(e.to_string()),
        }
    }
}

fn token_file() -> Option<PathBuf> {
    let base = match std::env::var_os("XDG_STATE_HOME") {
        Some(x) if !x.is_empty() => PathBuf::from(x),
        _ => {
            PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty())?).join(".local/state")
        }
    };
    Some(base.join("taptoyap").join("portal-token"))
}

fn token() -> Option<String> {
    let text = std::fs::read_to_string(token_file()?).ok()?;
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// Keep the token for the next session: each one is good once.
fn keep(token: &str) -> std::io::Result<()> {
    let file = token_file().ok_or_else(|| std::io::Error::other("no home directory"))?;
    std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
    // The token is this app's permission to type: nobody else reads it.
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&file)?
        .write_all(token.as_bytes())
}

async fn connect(hold: bool) -> std::result::Result<Open, Shut> {
    let bus = Connection::session().await.map_err(ashpd::Error::from)?;
    // Our name is that of the desktop file, which must be there. It counts only as the first word on a connection.
    // A portal older than 1.20 does not know the call and guesses as before.
    let options = HashMap::<&str, Variant<'_>>::new();
    let _ = bus
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.host.portal.Registry"),
            "Register",
            &("taptoyap", options),
        )
        .await;
    let remote = RemoteDesktop::with_connection(bus).await?;
    let session = remote.create_session(Default::default()).await?;
    let options = SelectDevicesOptions::default()
        .set_devices(DeviceType::KEYBOARD)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(token().as_deref());
    remote.select_devices(&session, options).await?.response()?;
    let started = remote
        .start(&session, None, Default::default())
        .await?
        .response()?;
    if !started.devices().contains(DeviceType::KEYBOARD) {
        return Err(Shut::No);
    }
    let remembered = match started.restore_token().map(keep) {
        None => false,
        Some(Ok(())) => true,
        Some(Err(e)) => {
            eprintln!("taptoyap: could not keep the permission to type: {e}");
            false
        }
    };
    Ok(Open {
        remote,
        session,
        once: remembered && !hold,
    })
}

/// Send `keys` in order and give the session back if it is one to keep. On a thread of its own, so
/// a desktop that hangs cannot hold the typing. The error is the desktop's own, or `None` when it
/// did not answer and may yet press them.
fn press(
    open: Open,
    keys: &[(Key, KeyState)],
) -> std::result::Result<Option<Open>, Option<String>> {
    let keys = keys.to_vec();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let sent = block_on(async {
            for (key, state) in keys {
                open.remote
                    .notify_keyboard_keysym(&open.session, key as i32, state, Default::default())
                    .await?;
            }
            Ok::<_, ashpd::Error>(())
        });
        if sent.is_err() || open.once {
            let _ = tx.send(sent.map(|()| None).map_err(|e| Some(e.to_string())));
            let _ = block_on(open.session.close());
        } else {
            let _ = tx.send(Ok(Some(open)));
        }
    });
    rx.recv_timeout(SILENT).unwrap_or(Err(None))
}

/// What the thread that asks hands back: the session, or `None` when nobody waited for it and it
/// need not be kept, since the next one opens without a question.
type Answer = std::result::Result<Option<Open>, Shut>;

#[derive(Default)]
pub(super) struct Portal {
    /// The desktop's answer, while it is outstanding.
    asking: Option<Receiver<Answer>>,
    /// The session kept between pastes.
    held: Option<Open>,
    /// Keep a session even when the next would open without a question (KDE).
    hold: bool,
    refused: bool,
}

impl Portal {
    /// Ask the person now, if this desktop has no permission kept, and return at once.
    pub(super) fn new(hold: bool) -> Portal {
        let asking = token()
            .is_none()
            .then(|| ask(hold, Arc::new(AtomicBool::new(false))));
        Portal {
            asking,
            hold,
            ..Portal::default()
        }
    }

    /// Send `keys` in order.
    pub(super) fn send(&mut self, keys: &[(Key, KeyState)]) -> Result<()> {
        let (open, was_open) = self.session()?;
        // The next yap waited no longer (`PASTED_WITHIN`), and its pop-up would get the keys.
        if POPUP_HAS_KEYBOARD.load(Ordering::SeqCst) {
            self.held = Some(open);
            return Err(Error::new("the next yap began before the paste key"));
        }
        let mut sent = press(open, keys);
        if was_open && matches!(sent, Err(Some(_))) {
            // The desktop ended it since the last yap: its portal restarted, or someone pressed stop.
            sent = press(self.session()?.0, keys);
        }
        self.held = sent.map_err(|e| {
            let e = e.unwrap_or_else(|| "no answer".into());
            Error::new(format!("the remote-input portal: {e}"))
        })?;
        Ok(())
    }

    /// A session to type in, and whether it was open already.
    fn session(&mut self) -> Result<(Open, bool)> {
        if let Some(rx) = &self.asking {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return Err(still_asking()),
                // It failed, which the journal has: try again now.
                Err(TryRecvError::Disconnected) | Ok(Err(Shut::Failed(_))) => self.asking = None,
                Ok(answer) => {
                    self.asking = None;
                    self.held = self.take(answer)?;
                }
            }
        }
        if self.refused {
            return Err(said_no());
        }
        if let Some(open) = self.held.take() {
            return Ok((open, true));
        }
        let wanted = Arc::new(AtomicBool::new(true));
        let rx = ask(self.hold, wanted.clone());
        match rx.recv_timeout(SILENT) {
            Ok(answer) => self
                .take(answer)?
                .map(|open| (open, false))
                .ok_or_else(|| Error::new("the remote-input portal: no session")),
            Err(_) => {
                wanted.store(false, Ordering::SeqCst);
                self.asking = Some(rx);
                Err(still_asking())
            }
        }
    }

    fn take(&mut self, answer: Answer) -> Result<Option<Open>> {
        answer.map_err(|shut| match shut {
            Shut::No => {
                self.refused = true;
                said_no()
            }
            Shut::Failed(e) => Error::new(format!("the remote-input portal: {e}")),
        })
    }
}

fn said_no() -> Error {
    Error::new(
        "the desktop was told that Tap to Yap may not type; the words are on the clipboard. \
         Start Tap to Yap again to be asked again",
    )
    .say("Not allowed to type")
}

fn still_asking() -> Error {
    Error::new(
        "the desktop is asking whether Tap to Yap may type and has no answer yet; the words \
         are on the clipboard",
    )
    .say("Allow typing first")
}

/// Open a session on a thread of its own. When `wanted` is off by the time it opens and it is good
/// for one paste only, it is closed again.
fn ask(hold: bool, wanted: Arc<AtomicBool>) -> Receiver<Answer> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let answer = block_on(async {
            let open = connect(hold).await?;
            if open.once && !wanted.load(Ordering::SeqCst) {
                let _ = open.session.close().await;
                return Ok(None);
            }
            Ok(Some(open))
        });
        if let Err(shut) = &answer {
            eprintln!("taptoyap: no permission to type from the desktop: {shut:?}");
            // A no ends what was remembered, so the next start asks again.
            if *shut == Shut::No
                && let Some(file) = token_file()
            {
                let _ = std::fs::remove_file(file);
            }
        }
        let _ = tx.send(answer);
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chord_presses_the_modifiers_first_and_lets_go_in_reverse() {
        let keys = chord(&[Key::Ctrl, Key::Shift], Key::V);
        let flat: Vec<_> = keys
            .iter()
            .map(|(k, s)| (*k, *s == KeyState::Pressed))
            .collect();
        assert_eq!(
            flat,
            [
                (Key::Ctrl, true),
                (Key::Shift, true),
                (Key::V, true),
                (Key::V, false),
                (Key::Shift, false),
                (Key::Ctrl, false),
            ]
        );
    }

    #[test]
    fn a_question_still_open_and_a_no_each_say_so_and_a_no_holds() {
        let keys = chord(&[Key::Ctrl], Key::V);
        let (tx, rx) = channel();
        let mut portal = Portal {
            asking: Some(rx),
            ..Portal::default()
        };
        let told = portal.send(&keys).unwrap_err();
        assert!(told.0.contains("no answer yet"));
        assert_eq!(told.plain(), "Allow typing first");
        tx.send(Err(Shut::No)).unwrap();
        // Told no, and the next yap is told again without a new question.
        for _ in 0..2 {
            let told = portal.send(&keys).unwrap_err();
            assert!(told.0.contains("may not type"));
            assert_eq!(told.plain(), "Not allowed to type");
        }
    }
}
