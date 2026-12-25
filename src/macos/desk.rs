//! The desk on macOS: the frontmost app stands for the focused window, the pasteboard for the
//! clipboard, and Command+V goes out as a synthesized key press, which macOS allows an app the
//! person has trusted for accessibility.
//!
//! macOS tells nobody that a program read the pasteboard, so a paste whose key went out is taken
//! to have landed (`Desk::reads` is `None`), as on a Linux desktop that cannot count either.

use super::{bundled, how_to_trust, presses, trusted};
use crate::typing::{self, Window};
use crate::{Error, Result};
use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{
    NSPasteboard, NSPasteboardContentsOptions, NSPasteboardTypeString, NSWorkspace,
};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventTapLocation};
use objc2_foundation::{NSString, ns_string};
use std::time::Duration;

/// The V key's place on the keyboard (`kVK_ANSI_V`). A layout that puts another letter there
/// (Dvorak) gets that letter's shortcut.
const V: u16 = 9;

/// What it does to the Mac, and the one thing it asks of it again and again, are held as functions, so a test of
/// what it refuses to do can hand it ones that do nothing.
pub struct Desk {
    put: fn(&str, bool) -> Result<()>,
    press: fn() -> Result<()>,
    presses: fn() -> u32,
    /// The app that got the last paste, and the count of presses with the paste's own key in it.
    last: Option<(String, u32)>,
}

impl Default for Desk {
    fn default() -> Self {
        Desk {
            put: |text, sensitive| autoreleasepool(|_| put_on(&*board()?, text, sensitive)),
            press: press_command_v,
            presses,
            last: None,
        }
    }
}

impl typing::Desk for Desk {
    /// By app, not by window: naming a window takes reading other apps' contents.
    fn focused(&mut self) -> Option<Window> {
        autoreleasepool(|_| {
            let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
            Some(Window {
                id: app.processIdentifier().to_string(),
                class: app.localizedName().unwrap_or_default().to_string(),
            })
        })
    }

    fn set(&mut self, text: &str, sensitive: bool) -> Result<()> {
        (self.put)(text, sensitive)
    }

    /// Nothing is offered that cannot be pasted: the typist then leaves the words on the clipboard
    /// and says so.
    fn offer(&mut self, text: &str) -> Result<()> {
        if !trusted(false) {
            return Err(Error::new(format!(
                "the words are on the clipboard; to have them pasted, {}",
                how_to_trust()
            )));
        }
        self.set(text, true)
    }

    fn paste(&mut self, _shift: bool, window: Option<&str>) -> Result<()> {
        if window == Some(std::process::id().to_string().as_str()) {
            return Err(Error::new(
                "a yap is not typed into Tap to Yap's own window",
            ));
        }
        // A bare binary runs in tests and from a terminal: it never presses a key.
        if !bundled() {
            return Err(Error::new(how_to_trust()));
        }
        let before = (self.presses)();
        (self.press)()?;
        self.last = window.map(|app| (app.to_string(), own_key_in(self.presses, before)));
        Ok(())
    }

    /// Return and shortcuts are presses, too: after a sent message, a new line or a change of apps by key it is no.
    fn right_behind(&mut self, window: Option<&str>) -> bool {
        self.last
            .as_ref()
            .is_some_and(|(app, count)| window == Some(app.as_str()) && (self.presses)() == *count)
    }
}

/// The count of presses with the paste's own key in it and no other, once macOS has counted it, a moment after it was
/// sent; `before` it, if macOS leaves it out.
fn own_key_in(presses: fn() -> u32, before: u32) -> u32 {
    for _ in 0..20 {
        if presses() != before {
            return before.wrapping_add(1);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    before
}

/// The clipboard, or for a test that runs the bare binary the board `TAPTOYAP_PASTEBOARD` names, so
/// that it leaves the person's clipboard alone: once it is set, whatever cannot use it is an error,
/// never the clipboard. The app takes no such name: any program can set what it is started with.
fn board() -> Result<Retained<NSPasteboard>> {
    let Some(name) = std::env::var_os("TAPTOYAP_PASTEBOARD") else {
        return Ok(NSPasteboard::generalPasteboard());
    };
    match name.to_str() {
        Some(name) if name.starts_with("taptoyap-") && !crate::signed_as_app() => {
            Ok(NSPasteboard::pasteboardWithName(&NSString::from_str(name)))
        }
        _ => Err(Error::new(
            "TAPTOYAP_PASTEBOARD names no board this may use",
        )),
    }
}

/// Put `text` on `board` for this Mac alone, so Handoff offers it to no other device of the
/// person's; `sensitive` marks it so clipboard histories skip it (nspasteboard.org).
fn put_on(board: &NSPasteboard, text: &str, sensitive: bool) -> Result<()> {
    board.prepareForNewContentsWithOptions(NSPasteboardContentsOptions::CurrentHostOnly);
    // SAFETY: a constant of the framework, set before any of our code runs.
    let plain = unsafe { NSPasteboardTypeString };
    let concealed = ns_string!("org.nspasteboard.ConcealedType");
    if board.setString_forType(&NSString::from_str(text), plain)
        && (!sensitive || board.setString_forType(ns_string!(""), concealed))
    {
        Ok(())
    } else {
        Err(Error::new("the clipboard did not take the words"))
    }
}

fn press_command_v() -> Result<()> {
    for key in command_v()? {
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&key));
    }
    Ok(())
}

/// Command+V, down and up. The flags are the event's own, so a modifier still held from the
/// trigger does not join in.
fn command_v() -> Result<[objc2_core_foundation::CFRetained<CGEvent>; 2]> {
    let key = |down| -> Result<_> {
        let event = CGEvent::new_keyboard_event(None, V, down)
            .ok_or_else(|| Error::new("macOS made no key press for the paste"))?;
        CGEvent::set_flags(Some(&event), CGEventFlags::MaskCommand);
        Ok(event)
    };
    Ok([key(true)?, key(false)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typing::Desk as _;
    use objc2_core_graphics::{CGEventField, CGEventType};

    #[test]
    fn the_words_are_put_there_whole_and_marked_for_histories_only_when_asked() {
        // A pasteboard of the test's own, never the person's clipboard.
        let board = NSPasteboard::pasteboardWithUniqueName();
        let concealed = ns_string!("org.nspasteboard.ConcealedType");
        for sensitive in [true, false] {
            put_on(&board, "Zwölf Grüße.", sensitive).unwrap();
            // SAFETY: a constant of the framework.
            let plain = board.stringForType(unsafe { NSPasteboardTypeString });
            assert_eq!(plain.unwrap().to_string(), "Zwölf Grüße.");
            assert_eq!(board.stringForType(concealed).is_some(), sensitive);
        }
        // SAFETY: the board is ours and used no more; without this it outlives the process.
        let () = unsafe { objc2::msg_send![&*board, releaseGlobally] };
    }

    #[test]
    fn the_paste_key_is_command_v_down_then_up() {
        let keys = command_v().unwrap();
        let read = |e: &CGEvent| {
            (
                CGEvent::r#type(Some(e)),
                CGEvent::integer_value_field(Some(e), CGEventField::KeyboardEventKeycode),
                CGEvent::flags(Some(e)),
            )
        };
        let command = CGEventFlags::MaskCommand;
        assert_eq!(read(&keys[0]), (CGEventType::KeyDown, 9, command));
        assert_eq!(read(&keys[1]), (CGEventType::KeyUp, 9, command));
    }

    #[test]
    fn a_bare_binary_presses_nothing_and_says_what_can() {
        // Never the real ones: were a check to break, the test would write to the person's clipboard
        // and paste into their window.
        let mut desk = Desk {
            put: |_, _| panic!("the clipboard was written"),
            press: || panic!("a key was pressed"),
            ..Desk::default()
        };
        for refused in [desk.offer("words"), desk.paste(false, None)] {
            assert!(refused.unwrap_err().to_string().contains("Tap to Yap.app"));
        }
        // Nor into its own settings window, from the bundle either.
        let own = std::process::id().to_string();
        let refused = desk.paste(false, Some(&own)).unwrap_err();
        assert!(refused.to_string().contains("own window"));
    }

    #[test]
    fn right_behind_is_the_same_app_with_nothing_pressed_since() {
        let after = |app: &str, count| {
            let mut desk = Desk {
                presses: || 8,
                last: Some((app.into(), count)),
                ..Desk::default()
            };
            desk.right_behind(Some("41"))
        };
        assert_eq!(
            [after("41", 8), after("41", 7), after("42", 8)],
            [true, false, false]
        );
        assert!(
            !Desk::default().right_behind(Some("41")),
            "nothing was pasted yet"
        );
        // A macOS that counts the paste's own key, one that does not, and a key pressed in the same moment.
        let count = [7, 8, 6].map(|before| own_key_in(|| 8, before));
        assert_eq!(count, [8, 8, 7]);
    }
}
