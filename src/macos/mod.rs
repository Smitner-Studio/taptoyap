//! What macOS has in place of the Linux parts, behind the same seams (`trigger::start`, `Desk`). A
//! part that is missing says so when it is asked for; none does nothing in silence.

use objc2_app_kit::{NSView, NSWorkspace};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use objc2_foundation::NSBundle;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::null;
use std::sync::OnceLock;

pub mod asleep;
mod clash;
mod desk;
mod earbud;
pub mod menu_bar;
pub mod microphone;
mod notice;
pub mod pointer;
pub mod trigger;

pub use desk::Desk;
pub use notice::start_failed;

/// Whether this process was started as the app bundle. Only the bundle asks macOS for anything: what
/// a bare binary asks for is granted to the terminal that started it, not to Tap to Yap. It says what
/// the app may ask for; what it must refuse hangs on `signed_as_app`, since the app's own binary
/// started through a link is no bundle and has its signature all the same.
pub fn bundled() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Where an installed app keeps its speech models, inside itself (`bundle.sh`). `None` for one built to
/// stay in its checkout and for a bare binary: those take the folder the environment names.
pub fn models() -> Option<PathBuf> {
    let resources = NSBundle::mainBundle()
        .resourcePath()
        .filter(|_| bundled())?;
    Some(PathBuf::from(resources.to_string()).join("models")).filter(|dir| dir.is_dir())
}

/// The app's identifier, in its Info.plist and its signature.
const ID: &str = "studio.smitner.taptoyap";

/// Whether this process runs code signed as the app, which is what macOS gives its permissions to.
/// The running code is judged, not a path. Yes too when macOS cannot tell, a file changed since the
/// start included: only a signature that is good and not the app's is a no.
pub fn signed_as_app() -> bool {
    static SIGNED: OnceLock<bool> = OnceLock::new();
    *SIGNED.get_or_init(|| maybe_signed_as(ID))
}

fn maybe_signed_as(id: &str) -> bool {
    /// The code is valid and fails the requirement (`errSecCSReqFailed`).
    const ANOTHER: i32 = -67050;
    let text = CFString::from_str(&format!("identifier \"{id}\""));
    let (mut me, mut rule) = (null(), null());
    // SAFETY: each call takes objects made by the ones before it, asked for only once those
    // succeeded, and writes one pointer. The two objects are kept for the life of the process.
    unsafe {
        SecCodeCopySelf(0, &mut me) != 0
            || SecRequirementCreateWithString(&text, 0, &mut rule) != 0
            || SecCodeCheckValidity(me, 0, rule) != ANOTHER
    }
}

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecCodeCopySelf(flags: u32, code: *mut *const c_void) -> i32;
    fn SecRequirementCreateWithString(text: &CFString, flags: u32, rule: *mut *const c_void)
    -> i32;
    fn SecCodeCheckValidity(code: *const c_void, flags: u32, rule: *const c_void) -> i32;
}

/// Whether the person has trusted this app for accessibility, which macOS wants before an app may
/// watch the modifier keys or press Command+V. With `ask`, macOS shows them where to allow it.
fn trusted(ask: bool) -> bool {
    if !bundled() {
        return false;
    }
    // SAFETY: a constant of the framework, set before any of our code runs.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = CFDictionary::from_slices(&[key], &[CFBoolean::new(ask)]);
    // SAFETY: the dictionary holds the one option the function documents, a CFBoolean.
    unsafe { AXIsProcessTrustedWithOptions(options.as_opaque()) != 0 }
}

/// How many keys and mouse buttons went down in this login session so far, as macOS counts them: a number
/// that never says which, where or when. Modifier keys and repeats are not in it.
fn presses() -> u32 {
    [
        CGEventType::KeyDown,
        CGEventType::LeftMouseDown,
        CGEventType::RightMouseDown,
        CGEventType::OtherMouseDown,
    ]
    .map(|kind| {
        CGEventSource::counter_for_event_type(CGEventSourceStateID::CombinedSessionState, kind)
    })
    .into_iter()
    .fold(0, u32::wrapping_add)
}

/// What the pop-up says when the words were not typed. Both fit the smaller style's line.
pub fn not_typed() -> &'static str {
    if bundled() && !trusted(false) {
        "Press ⌘V, or allow typing"
    } else {
        "Not typed: press ⌘V"
    }
}

/// What to do when `trusted` says no. The setting's name differs between macOS versions.
fn how_to_trust() -> &'static str {
    if bundled() {
        "allow Tap to Yap in System Settings, Privacy & Security, under Accessibility (macOS 27: Device Control and Data Access; from 27.3: System & App Protection Override)"
    } else {
        "macOS gives this to an app: open Tap to Yap.app"
    }
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXIsProcessTrustedWithOptions(options: &CFDictionary) -> u8;
}

/// Whether "Reduce motion" is on in System Settings.
pub fn calm() -> bool {
    // SAFETY: the getter takes nothing and returns a BOOL.
    unsafe {
        objc2::msg_send![
            &*NSWorkspace::sharedWorkspace(),
            accessibilityDisplayShouldReduceMotion
        ]
    }
}

/// Let every click through `window` to what is below, and draw no shadow round its clear edge.
pub fn click_through(window: &gpui::Window) {
    let handle = HasWindowHandle::window_handle(window).map(|h| h.as_raw());
    let Ok(RawWindowHandle::AppKit(handle)) = handle else {
        return;
    };
    // SAFETY: GPUI's window is alive for the call, on the main thread, and so is its view.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    if let Some(window) = view.window() {
        window.setIgnoresMouseEvents(true);
        window.setHasShadow(false);
        // Closing the settings hides the app; a yap that is running still shows.
        window.setCanHide(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_the_app_unless_its_good_signature_says_another_name() {
        // Cargo's binary is signed by the linker, under a name of its own.
        assert!(!signed_as_app());
        // A question macOS cannot read is no answer, and that counts as the app.
        assert!(maybe_signed_as("\""));
        // Nor does it take a folder that lies beside it for the app's own models.
        assert_eq!(models(), None);
    }

    #[test]
    fn the_name_asked_for_is_the_one_the_app_is_signed_with() {
        let read = |f| std::fs::read_to_string(format!("{}/{f}", env!("CARGO_MANIFEST_DIR")));
        let (plist, script) = ("share/macos/Info.plist", "share/macos/bundle.sh");
        assert!(
            read(plist)
                .unwrap()
                .contains(&format!("<string>{ID}</string>"))
        );
        assert!(read(script).unwrap().contains(&format!("\nid={ID}\n")));
    }
}
