//! Where the pointer is, and the display the person is on: what `ui/pointer.rs` asks Hyprland on
//! Linux. AppKit and Core Graphics answer without a permission.

use objc2::MainThreadMarker;
use objc2_app_kit::NSScreen;
use objc2_core_graphics::{CGDisplayBounds, CGEvent};
use objc2_foundation::{NSNumber, ns_string};

/// The display with the window that has the keyboard, whichever app's, by GPUI's id for it.
pub fn active_display() -> Option<u32> {
    let screen = NSScreen::mainScreen(MainThreadMarker::new()?)?;
    let number = screen
        .deviceDescription()
        .objectForKey(ns_string!("NSScreenNumber"))?;
    Some(number.downcast::<NSNumber>().ok()?.unsignedIntValue())
}

/// How tall that display is, in points.
pub fn focused_height() -> Option<f32> {
    let screen = NSScreen::mainScreen(MainThreadMarker::new()?)?;
    Some(screen.frame().size.height as f32)
}

/// Where the pointer is across one yap, seen from the pop-up.
#[derive(Default)]
pub struct Pointer {
    /// The pop-up's centre, in points from the top left of the main display.
    centre: Option<(f64, f64)>,
}

impl Pointer {
    /// For a pop-up whose centre is at `x`, `y` on `display`.
    pub fn on(display: u32, x: f32, y: f32) -> Pointer {
        let origin = CGDisplayBounds(display).origin;
        Pointer {
            centre: Some((origin.x + f64::from(x), origin.y + f64::from(y))),
        }
    }

    /// How many points right of and below the pop-up's centre the pointer is.
    pub fn offset(&mut self) -> Option<(f32, f32)> {
        let (x, y) = self.centre?;
        let at = CGEvent::location(Some(&*CGEvent::new(None)?));
        Some(((at.x - x) as f32, (at.y - y) as f32))
    }
}
