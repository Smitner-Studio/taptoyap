//! The double tap of the Command key.
//!
//! The app never reads the keyboard: it asks macOS for modifier changes and nothing else
//! (`NSEventMask::FlagsChanged`), so no letter and no other key press ever reaches this process.
//! An event says which modifiers are down and when that changed. Whether Command was pressed for a
//! shortcut or a click shows in macOS's own count of presses, read at each change: when it moved,
//! something else was pressed, and that is all the app learns.
//!
//! macOS lets an app watch these only once the person has trusted it for accessibility, the same
//! grant the paste needs. The monitor is there only while the trigger is on and the app is not Off.
//! AppKit wants it on the main thread; a thread of its own follows the event stream and asks for it
//! to be added or removed.

use super::{bundled, clash, earbud, how_to_trust, menu_bar, microphone, notice, trusted};
use crate::config::{Config, TriggerConfig};
use crate::control::Command;
use crate::core::Handle;
use crate::event::{Bus, Event, State};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags};
use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

/// How often the grant is looked for while it is missing, since macOS announces it to nobody, and
/// the earbud while its trigger is on.
const CHECK: Duration = Duration::from_secs(2);
/// How often the earbud's tap is taken back while its trigger is on: the longest that another app
/// can keep it.
const AGAIN: Duration = Duration::from_secs(1);

/// Called once at start of `taptoyap run`, before the UI takes the main thread. Runs the
/// double-tap and the earbud tap, and asks for the two things a yap needs of macOS: the
/// microphone, then the trust, which the paste needs whatever starts the yap.
pub fn start(cfg: &Config, handle: &Handle, bus: &Bus) {
    if !bundled() {
        let how = how_to_trust();
        return eprintln!("taptoyap: no trigger and no paste: {how}; `taptoyap toggle` works");
    }
    let (events, handle) = (bus.subscribe(), handle.clone());
    let (mut on, mut wanted) = (true, cfg.trigger.clone());
    std::thread::spawn(move || {
        // One question at a time.
        microphone::ask();
        let mut allowed = trusted(true);
        if !allowed {
            let how = how_to_trust();
            eprintln!("taptoyap: no double-tap and no paste yet: {how}");
        }
        let (mut watching, mut holding) = (false, false);
        let mut claimed = Instant::now();
        loop {
            if !allowed && trusted(false) {
                allowed = true;
                DispatchQueue::main().exec_async(menu_bar::refresh);
            }
            let watch = on && allowed && wanted.super_double_tap;
            let earbud = on && wanted.bluetooth_tap;
            microphone::TAPPED.store(earbud, Ordering::Relaxed);
            let hold = earbud && microphone::earbud_in_use();
            if std::mem::replace(&mut watching, watch) != watch {
                if watch {
                    clash::tell();
                    if !microphone::refused() {
                        notice::welcome(&handle, wanted.bluetooth_tap);
                    }
                }
                let handle = watch.then(|| handle.clone());
                DispatchQueue::main().exec_async(move || monitor(handle));
            }
            if std::mem::replace(&mut holding, hold) != hold {
                let handle = hold.then(|| handle.clone());
                DispatchQueue::main().exec_async(move || earbud::hold(handle));
            } else if hold && claimed.elapsed() >= AGAIN {
                claimed = Instant::now();
                DispatchQueue::main().exec_async(earbud::again);
            }
            let event = if allowed && !earbud {
                events.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                events.recv_timeout(if hold { AGAIN } else { CHECK })
            };
            match event {
                Ok(event) => {
                    follow(&event, &mut on, &mut wanted);
                    if let Event::State(state) = event {
                        let yapping = state == State::Listening;
                        DispatchQueue::main().exec_async(move || earbud::yapping(yapping));
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

fn follow(event: &Event, on: &mut bool, wanted: &mut TriggerConfig) {
    match event {
        Event::State(state) => *on = *state != State::Off,
        Event::Config(cfg) => *wanted = cfg.trigger.clone(),
        _ => {}
    }
}

thread_local! {
    /// The monitors that are installed; the main thread's.
    static MONITORS: RefCell<Vec<Retained<AnyObject>>> = const { RefCell::new(Vec::new()) };
}

/// Watch the modifiers for `handle`, or with none stop. Runs on the main thread.
fn monitor(handle: Option<Handle>) {
    MONITORS.with_borrow_mut(|monitors| {
        for monitor in monitors.drain(..) {
            // SAFETY: it came from the add below and is removed once.
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        let Some(handle) = handle else { return };
        let key = Rc::new(Cell::new(CommandKey::default()));
        let (theirs, own) = ((handle.clone(), key.clone()), (handle, key));
        // One for the keys other apps get, one for those the settings window gets.
        monitors.extend(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::FlagsChanged,
            &block2::RcBlock::new(move |event: NonNull<NSEvent>| {
                // SAFETY: AppKit passes a live event.
                changed(unsafe { event.as_ref() }, presses(), &theirs.1, &theirs.0);
            }),
        ));
        // SAFETY: the block returns the event it was given, which AppKit then delivers.
        monitors.extend(unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::FlagsChanged,
                &block2::RcBlock::new(move |event: NonNull<NSEvent>| {
                    changed(event.as_ref(), presses(), &own.1, &own.0);
                    event.as_ptr()
                }),
            )
        });
    });
}

/// How many keys and clicks went down in this login session so far, as macOS counts them: a number
/// that never says which, where or when. Modifier keys and repeats are not in it.
fn presses() -> u32 {
    [CGEventType::KeyDown, CGEventType::LeftMouseDown]
        .map(|kind| {
            CGEventSource::counter_for_event_type(CGEventSourceStateID::CombinedSessionState, kind)
        })
        .into_iter()
        .fold(0, u32::wrapping_add)
}

/// Tell the core, which holds the double-tap rule, what this change of the modifiers means.
fn changed(event: &NSEvent, presses: u32, key: &Cell<CommandKey>, handle: &Handle) {
    let flags = event.modifierFlags();
    let others = NSEventModifierFlags::Shift
        | NSEventModifierFlags::Control
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Function;
    let down = flags.contains(NSEventModifierFlags::Command);
    let before = key.replace(CommandKey { down, presses });
    // Caps Lock is not among the others, since it stays on, but its key counts like any: Command
    // did not move, so it was another.
    let another = down == before.down || flags.intersects(others);
    if another || presses != before.presses {
        // The core forgets a press under way too, so the release of a shortcut is no tap.
        handle.post(Command::TapCancel);
    }
    if !another {
        // Seconds since the machine started, stamped when the key moved.
        let ms = (event.timestamp() * 1000.0) as u64;
        let tap = if down {
            Command::TapDown
        } else {
            Command::TapUp
        };
        handle.post(tap(ms));
    }
}

/// Command as the last change of the modifiers left it, and the count of presses then.
#[derive(Default)]
struct CommandKey {
    down: bool,
    presses: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::default_capture;
    use crate::config::{EngineConfig, EngineKind};
    use crate::core::{Parts, spawn};
    use crate::typing::StdoutSink;
    use objc2_app_kit::NSEventType;
    use objc2_foundation::{NSPoint, NSString};

    const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
    const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
    const CAPS: NSEventModifierFlags = NSEventModifierFlags::CapsLock;
    const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();

    /// Run modifier changes, each at its ms, through real events and a real core, with no other
    /// key pressed; whether a yap was running after each. While one runs the time between them passes, since
    /// a yap's first moment is the clock's.
    fn yapping(changes: &[(u64, NSEventModifierFlags)]) -> Vec<bool> {
        let still: Vec<_> = changes.iter().map(|&(ms, flags)| (ms, flags, 7)).collect();
        counted(&still)
    }

    /// The same, with macOS's count of presses as it stood at each change.
    fn counted(changes: &[(u64, NSEventModifierFlags, u32)]) -> Vec<bool> {
        let config = Config {
            engine: EngineConfig {
                name: EngineKind::Stub,
                ..Default::default()
            },
            ..Default::default()
        };
        let parts = Parts {
            config,
            load: Box::new(|| Ok(Config::default())),
            build: Box::new(|cfg| Ok((crate::transcribe::build(cfg)?, default_capture(cfg)?))),
            sink: Box::new(StdoutSink),
        };
        let (handle, _core) = spawn(parts, Bus::new()).unwrap();
        let key = Cell::default();
        let (mut last, mut running) = (0, false);
        changes
            .iter()
            .map(|&(ms, flags, presses)| {
                if running {
                    std::thread::sleep(Duration::from_millis(ms - last));
                }
                let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                    NSEventType::FlagsChanged,
                    NSPoint::ZERO,
                    flags,
                    ms as f64 / 1000.0,
                    0,
                    None,
                    &NSString::new(),
                    &NSString::new(),
                    false,
                    55,
                )
                .unwrap();
                changed(&event, presses, &key, &handle);
                last = ms;
                running = handle.status().to_string().contains("state=listening");
                running
            })
            .collect()
    }

    #[test]
    fn two_taps_of_command_start_a_yap_and_one_ends_it() {
        let taps = [
            (9000, COMMAND),
            (9080, NONE),
            (9200, COMMAND),
            (9280, NONE),
            (9900, COMMAND),
            (9980, NONE),
        ];
        assert_eq!(yapping(&taps), [false, false, false, true, true, false]);
        // A third press goes up 150 ms after the second: it is still the double tap. The next one ends the yap.
        let third = [&taps[..4], &[(9350, COMMAND), (9430, NONE)], &taps[4..]].concat();
        assert_eq!(yapping(&third)[3..], [true, true, true, true, false]);
        // Caps Lock being on is no other key.
        let locked = taps.map(|(ms, flags)| (ms, flags | CAPS));
        assert_eq!(yapping(&locked)[3..], [true, true, false]);
    }

    #[test]
    fn slow_taps_and_a_held_command_start_nothing() {
        let slow = [(9000, COMMAND), (9050, NONE), (9500, COMMAND), (9550, NONE)];
        assert_eq!(yapping(&slow), [false; 4]);
        let held = [(9000, COMMAND), (9350, NONE), (9400, COMMAND), (9750, NONE)];
        assert_eq!(yapping(&held), [false; 4]);
    }

    #[test]
    fn another_modifier_in_between_or_held_cancels_the_double_tap() {
        let between = [
            (9000, COMMAND),
            (9050, NONE),
            (9100, SHIFT),
            (9150, NONE),
            (9200, COMMAND),
            (9250, NONE),
        ];
        assert_eq!(yapping(&between), [false; 6]);
        let caps_lock = [
            (9000, COMMAND),
            (9050, NONE),
            (9100, CAPS),
            (9200, COMMAND | CAPS),
            (9250, CAPS),
        ];
        assert_eq!(yapping(&caps_lock), [false; 5]);
        let held = [
            (9000, SHIFT),
            (9050, COMMAND | SHIFT),
            (9100, SHIFT),
            (9200, COMMAND | SHIFT),
            (9250, SHIFT),
        ];
        assert_eq!(yapping(&held), [false; 5]);
        let during = [
            (9000, COMMAND),
            (9050, NONE),
            (9100, COMMAND),
            (9120, COMMAND | SHIFT),
            (9140, COMMAND),
            (9160, NONE),
        ];
        assert_eq!(yapping(&during), [false; 6]);
        // The next clean pair counts.
        let after = [
            &between[..4],
            &[(9600, COMMAND), (9650, NONE), (9750, COMMAND), (9800, NONE)],
        ]
        .concat();
        assert_eq!(yapping(&after)[4..], [false, false, false, true]);
    }

    /// Two presses of Command, the second one `gap` ms after the first and each held for `held`,
    /// with the count at each of the four changes.
    fn pair(gap: u64, held: u64, presses: [u32; 4]) -> [(u64, NSEventModifierFlags, u32); 4] {
        let [a, b, c, d] = presses;
        [
            (9000, COMMAND, a),
            (9000 + held, NONE, b),
            (9000 + gap, COMMAND, c),
            (9000 + gap + held, NONE, d),
        ]
    }

    #[test]
    fn a_window_managers_control_command_shortcut_starts_nothing_and_leaves_the_next_double_tap() {
        const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
        let both = COMMAND | CONTROL;
        // The key itself may be missing from the count: a window manager can keep it to itself.
        for (pressed, released) in [
            (CONTROL, COMMAND),
            (CONTROL, CONTROL),
            (COMMAND, COMMAND),
            (COMMAND, CONTROL),
        ] {
            let shortcut = [
                (9000, pressed),
                (9040, both),
                (9200, released),
                (9240, NONE),
            ];
            let again = shortcut.map(|(ms, flags)| (ms + 300, flags));
            let taps = [(9700, COMMAND), (9760, NONE), (9900, COMMAND), (9960, NONE)];
            let yaps = yapping(&[shortcut, again, taps].concat());
            assert_eq!(
                yaps.iter().position(|&on| on),
                Some(11),
                "{pressed:?} {released:?}"
            );
        }
    }

    #[test]
    fn quick_shortcuts_start_nothing_at_any_speed() {
        for (gap, held) in [(90, 50), (150, 90), (250, 120), (400, 200), (400, 300)] {
            // Copy then paste, two Command+clicks: each press moves the count.
            assert_eq!(counted(&pair(gap, held, [7, 8, 8, 9])), [false; 4]);
            // A shortcut then a tap, a tap then a shortcut.
            assert_eq!(counted(&pair(gap, held, [7, 8, 8, 8])), [false; 4]);
            assert_eq!(counted(&pair(gap, held, [7, 7, 7, 8])), [false; 4]);
        }
    }

    #[test]
    fn typing_up_to_a_double_tap_and_on_after_it_does_not_hold_it_up() {
        // Five more letters since Command last moved, and more after the yap began.
        let mut taps = [pair(900, 60, [2, 3, 3, 4]), pair(200, 60, [9, 9, 9, 9])].concat();
        for tap in &mut taps[4..] {
            tap.0 += 5000;
        }
        taps.push((14900, SHIFT, 15));
        let yaps = [false, false, false, false, false, false, false, true, true];
        assert_eq!(counted(&taps), yaps);
        // A letter between the two taps parts them.
        assert_eq!(counted(&pair(200, 60, [9, 9, 10, 10])), [false; 4]);
    }

    #[test]
    fn a_shortcut_does_not_end_a_yap_and_a_tap_does() {
        let yap = [
            &pair(200, 60, [7; 4])[..],
            &[(9900, COMMAND, 7), (9960, NONE, 8)],
            &[(10500, COMMAND, 8), (10560, NONE, 8)],
        ]
        .concat();
        assert_eq!(counted(&yap)[3..], [true, true, true, true, false]);
    }

    #[test]
    fn a_count_that_jumps_wraps_or_falls_back_is_a_press_and_one_that_stands_still_is_none() {
        for moved in [[7, 900, 900, 900], [u32::MAX, 0, 0, 0], [7, 0, 0, 0]] {
            assert_eq!(counted(&pair(200, 60, moved)), [false; 4]);
        }
        for still in [0, 7, u32::MAX] {
            let taps = counted(&pair(200, 60, [still; 4]));
            assert_eq!(taps, [false, false, false, true]);
        }
    }
}
