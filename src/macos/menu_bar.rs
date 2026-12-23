//! The menu bar item: what the tray is on Linux, with the same actions. A click opens its menu,
//! as every item there does, so switching the app Off is an entry of the menu. The icon is the
//! lemon of `ui::mark`: struck through while Off, and its mouth goes with the voice while yapping. It has
//! the menu bar's own colour throughout.
//!
//! AppKit wants it on the main thread; a thread of its own follows the event stream.

use super::{asleep, bundled, microphone, trusted};
use crate::control::Command;
use crate::core::Handle;
use crate::event::{Event, State};
use crate::ui::feel::Feel;
use crate::ui::mark::{self, Mark};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSBitmapImageRep, NSDeviceRGBColorSpace, NSImage, NSMenu, NSMenuDelegate, NSMenuItem,
    NSStatusBar, NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSSize, NSString};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The mouth moves at most this often: a lip's pace, and few enough redraws to cost nothing.
const MOUTH_STEP: Duration = Duration::from_millis(90);

/// Show the item and keep it on the core's state; `ui.tray` shows or hides it again on each
/// `Event::Config`. Called before the UI takes the main thread, which then draws it.
pub fn start(handle: Handle, events: Receiver<Event>, mut shown: bool) {
    std::thread::spawn(move || {
        let mut state = State::Idle;
        let show = |state, shown: bool| {
            let handle = handle.clone();
            DispatchQueue::main().exec_async(move || draw(shown.then_some((state, handle))));
        };
        show(state, shown);
        // The mouth as drawn, the widest it was since then, and when that was.
        let (mut open, mut peak, mut moved) = (0, 0.0f32, Instant::now());
        let mut feel = Feel::default();
        for event in events {
            let before = (state, shown);
            match event {
                Event::State(s) => {
                    state = s;
                    (open, peak) = (0, 0.0);
                    feel = feel.next();
                }
                Event::Level(rms) if shown && state == State::Listening => {
                    feel.hear(Some(rms));
                    peak = peak.max(feel.face(true).open);
                    if moved.elapsed() >= MOUTH_STEP {
                        let next = mark::mouth(peak);
                        (peak, moved) = (0.0, Instant::now());
                        if next != open {
                            open = next;
                            DispatchQueue::main().exec_async(move || speak(next));
                        }
                    }
                }
                Event::Config(c) => shown = c.ui.tray,
                // It may be the microphone that was refused, which the icon shows.
                Event::Error(_) => DispatchQueue::main().exec_async(refresh),
                _ => {}
            }
            if before != (state, shown) {
                show(state, shown);
            }
        }
    });
}

thread_local! {
    /// The item and what its menu calls; the main thread's.
    static ITEM: RefCell<Option<(Retained<NSStatusItem>, Retained<Actions>)>> =
        const { RefCell::new(None) };
}

fn draw(item: Option<(State, Handle)>) {
    let main = MainThreadMarker::new().expect("the main queue is the main thread");
    ITEM.with_borrow_mut(|slot| {
        let bar = NSStatusBar::systemStatusBar();
        let Some((state, handle)) = item else {
            if let Some((item, _)) = slot.take() {
                bar.removeStatusItem(&item);
            }
            return;
        };
        let (item, actions) = slot.get_or_insert_with(|| {
            let item = bar.statusItemWithLength(NSVariableStatusItemLength);
            let actions = Actions::new(handle, main);
            let menu = NSMenu::new(main);
            // Each entry says itself whether it can be picked.
            menu.setAutoenablesItems(false);
            menu.setDelegate(Some(ProtocolObject::from_ref(&*actions)));
            item.setMenu(Some(&menu));
            (item, actions)
        });
        actions.ivars().state.set(state);
        if let Some(button) = item.button(main) {
            paint(&button, state, 0);
        }
    });
}

/// Draw the icon again: what macOS allows has changed.
pub fn refresh() {
    speak(0);
}

/// Draw the icon with its mouth this far open, which only a yap shows.
fn speak(open: u8) {
    let main = MainThreadMarker::new().expect("the main queue is the main thread");
    ITEM.with_borrow(|item| {
        if let Some((item, actions)) = item
            && let Some(button) = item.button(main)
        {
            paint(&button, actions.ivars().state.get(), open);
        }
    });
}

fn paint(button: &NSStatusBarButton, state: State, open: u8) {
    let (mark, says) = face(state, open);
    let says = NSString::from_str(says);
    let image = image(mark);
    image.setAccessibilityDescription(Some(&says));
    button.setImage(Some(&image));
    button.setToolTip(Some(&says));
}

/// The mark as a template, which macOS colours to suit the menu bar: 18 points to a side, drawn
/// for a plain and for a Retina display.
fn image(mark: Mark) -> Retained<NSImage> {
    let size = NSSize::new(18.0, 18.0);
    let image = NSImage::initWithSize(NSImage::alloc(), size);
    for n in [18, 36] {
        // SAFETY: no planes are passed, so AppKit allocates them: n rows of n pixels, 4 bytes each.
        let rep = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                n as isize,
                n as isize,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                4 * n as isize,
                32,
            )
        };
        let Some(rep) = rep else { continue };
        // Black at the mark's cover: a template's colour is not read.
        let pixels: Vec<u8> = mark::alpha(mark, n)
            .into_iter()
            .flat_map(|a| [0, 0, 0, a])
            .collect();
        // SAFETY: the bitmap was just made with exactly this many bytes.
        unsafe {
            rep.bitmapData()
                .copy_from_nonoverlapping(pixels.as_ptr(), pixels.len())
        };
        rep.setSize(size);
        image.addRepresentation(&rep);
    }
    image.setTemplate(true);
    image
}

/// Whether macOS still keeps something from the app that a yap needs.
fn missing() -> bool {
    bundled() && (microphone::refused() || !trusted(false))
}

/// The icon and what it says, by state.
fn face(state: State, open: u8) -> (Mark, &'static str) {
    match state {
        State::Off => (Mark::Off, "Tap to Yap (off)"),
        State::Listening => (Mark::Yapping(open), "Tap to Yap (yapping)"),
        _ if missing() => (
            Mark::Problem,
            "Tap to Yap needs your permission: click here",
        ),
        _ if !asleep::why().is_empty() => (Mark::Asleep, "Tap to Yap (the earbud's tap is asleep)"),
        _ => (Mark::Idle, "Tap to Yap"),
    }
}

/// Fill `menu`, which is about to open.
fn fill(menu: &NSMenu, actions: &Actions) {
    menu.removeAllItems();
    let (main, state) = (actions.mtm(), actions.ivars().state.get());
    let entry = |title: &str, action, enabled| {
        // SAFETY: `Actions` has every selector passed here, each taking the sender.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(main),
                &NSString::from_str(title),
                Some(action),
                &NSString::new(),
            )
        };
        let target: &AnyObject = actions;
        // SAFETY: the target outlives the menu: `ITEM` holds both.
        unsafe { item.setTarget(Some(target)) };
        item.setEnabled(enabled);
        menu.addItem(&item);
    };
    // What macOS still keeps from the app comes first: without it a yap goes nowhere, and the
    // question macOS asked at the start is long gone from the screen.
    if bundled() && microphone::refused() {
        entry("Allow the Microphone…", sel!(microphone:), true);
    }
    if bundled() && !trusted(false) {
        entry("Allow Typing and Double-Tap…", sel!(trust:), true);
    }
    for line in asleep::why() {
        entry(&line, sel!(toggle:), false);
    }
    if menu.numberOfItems() > 0 {
        menu.addItem(&NSMenuItem::separatorItem(main));
    }
    let (yap, off) = (state == State::Listening, state == State::Off);
    let title = if yap { "Stop Yapping" } else { "Start Yapping" };
    entry(title, sel!(toggle:), !off);
    let (title, action) = if off {
        ("Turn On", sel!(on:))
    } else {
        ("Turn Off", sel!(off:))
    };
    entry(title, action, true);
    menu.addItem(&NSMenuItem::separatorItem(main));
    entry("Settings…", sel!(settings:), true);
    entry("Quit Tap to Yap", sel!(quit:), true);
}

/// Open System Settings at one of its privacy lists.
fn open_pane(list: &str) {
    let pane = format!("x-apple.systempreferences:com.apple.preference.security?{list}");
    if let Err(e) = std::process::Command::new("/usr/bin/open")
        .arg(pane)
        .spawn()
    {
        eprintln!("taptoyap: open: {e}");
    }
}

struct Ivars {
    handle: Handle,
    state: Cell<State>,
}

define_class!(
    /// What the menu's entries call.
    // SAFETY: NSObject asks nothing of a subclass, and `Actions` has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    struct Actions;

    // SAFETY: NSObjectProtocol asks nothing more.
    unsafe impl NSObjectProtocol for Actions {}

    // SAFETY: the one method has the signature the protocol gives it.
    unsafe impl NSMenuDelegate for Actions {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            fill(menu, self);
        }
    }

    impl Actions {
        #[unsafe(method(microphone:))]
        fn microphone(&self, _: Option<&AnyObject>) {
            open_pane("Privacy_Microphone");
        }

        #[unsafe(method(trust:))]
        fn trust(&self, _: Option<&AnyObject>) {
            // The question asked at the start put the app on this list.
            open_pane("Privacy_Accessibility");
        }

        #[unsafe(method(toggle:))]
        fn toggle(&self, _: Option<&AnyObject>) {
            self.ivars().handle.post(Command::Toggle);
        }

        #[unsafe(method(on:))]
        fn on(&self, _: Option<&AnyObject>) {
            self.ivars().handle.post(Command::On);
        }

        #[unsafe(method(off:))]
        fn off(&self, _: Option<&AnyObject>) {
            self.ivars().handle.post(Command::Off);
        }

        #[unsafe(method(settings:))]
        fn settings(&self, _: Option<&AnyObject>) {
            self.ivars().handle.post(Command::Settings);
        }

        /// The same road as a stop from outside (`main.rs`): the running yap ends and its words
        /// land before the process does.
        #[unsafe(method(quit:))]
        fn quit(&self, _: Option<&AnyObject>) {
            // SAFETY: raise(3) reads no memory, and the process handles SIGTERM.
            unsafe { libc::raise(libc::SIGTERM) };
        }
    }
);

impl Actions {
    fn new(handle: Handle, main: MainThreadMarker) -> Retained<Actions> {
        let state = Cell::new(State::Idle);
        let this = Actions::alloc(main).set_ivars(Ivars { handle, state });
        // SAFETY: NSObject's init, on a fresh object.
        unsafe { msg_send![super(this), init] }
    }
}
