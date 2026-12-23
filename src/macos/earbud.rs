//! The earbud tap. macOS hands a tap to one app, the one that is "now playing", as a play or pause
//! command that says when and not from where (`MPRemoteCommandEvent`): an earbud, a headset's
//! button and the keyboard's play key are alike. The play key is no trigger, so this one is off
//! until chosen. While it is on and sound goes to a Bluetooth device, a tap always yaps: any app can
//! take the role in passing, one that plays nothing too, and keeps it, and macOS tells nobody who
//! has it, so Tap to Yap takes it back every second (`again`), whatever plays.
//! A yap counts as playing and the wait for one as paused, but an earbud's tap arrives as play all
//! the same, in a yap too (measured with AirPods on macOS 27), so play starts a yap and ends one. A
//! bare pause (an earbud taken out of the ear sends one) ends a yap and never starts one.

use super::microphone::earbud_in_use;
use crate::control::Command;
use crate::core::Handle;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSString, ns_string};
use objc2_media_player::{
    MPMediaItemPropertyTitle, MPNowPlayingInfoCenter, MPNowPlayingPlaybackState, MPRemoteCommand,
    MPRemoteCommandCenter, MPRemoteCommandEvent, MPRemoteCommandHandlerStatus,
};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::time::{Duration, Instant};

type Taken = (Retained<MPRemoteCommand>, Retained<AnyObject>);

thread_local! {
    /// The commands taken and what they were given to; the main thread's.
    static TAKEN: RefCell<Vec<Taken>> = const { RefCell::new(Vec::new()) };
    static YAPPING: Cell<bool> = const { Cell::new(false) };
    static ENDED: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Take the play control for `handle`, or with none let it go. Runs on the main thread.
pub fn hold(handle: Option<Handle>) {
    // SAFETY: the shared objects of the framework, used on the main thread. Each target removed is
    // the one its command returned.
    unsafe {
        let playing = MPNowPlayingInfoCenter::defaultCenter();
        TAKEN.with_borrow_mut(|taken| {
            for (command, target) in taken.drain(..) {
                command.removeTarget(Some(&target));
            }
            let Some(handle) = handle else {
                playing.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                playing.setNowPlayingInfo(None);
                return;
            };
            let center = MPRemoteCommandCenter::sharedCommandCenter();
            for (command, pause) in [
                (center.togglePlayPauseCommand(), false),
                (center.playCommand(), false),
                (center.pauseCommand(), true),
            ] {
                let handle = handle.clone();
                let tapped = block2::RcBlock::new(move |_: NonNull<MPRemoteCommandEvent>| {
                    // Asked again: the earbud may be gone since the last look.
                    let ended = ENDED.get().map(|at| at.elapsed());
                    if counts(pause, YAPPING.get(), ended) && earbud_in_use() {
                        handle.post(Command::Earbud);
                    }
                    MPRemoteCommandHandlerStatus::Success
                });
                let target = command.addTargetWithHandler(&tapped);
                taken.push((command, target));
            }
            let title: &AnyObject = ns_string!("Tap to Yap");
            let info: Retained<NSDictionary<NSString, AnyObject>> =
                NSDictionary::from_slices(&[MPMediaItemPropertyTitle], &[title]);
            playing.setNowPlayingInfo(Some(&info));
            // The role goes to an app that plays; one that has paused keeps it.
            playing.setPlaybackState(MPNowPlayingPlaybackState::Playing);
            playing.setPlaybackState(playback());
        });
    }
}

/// How long after a yap ended a tap starts none: an impatient second one, or the same one a second time,
/// where macOS also gave it to the microphone as a mute. A yap's beginning is the core's (`core::GESTURE`).
const SETTLE: Duration = Duration::from_secs(1);

/// Whether a command may start or end a yap; the last one `ended` so long ago.
fn counts(pause: bool, yapping: bool, ended: Option<Duration>) -> bool {
    yapping || !pause && ended.is_none_or(|ended| ended >= SETTLE)
}

/// Take the role back from whoever has it. Runs on the main thread. macOS gives it to the app whose
/// state changes to playing, so the state is changed and changed back.
pub fn again() {
    if TAKEN.with_borrow(|taken| taken.is_empty()) {
        return;
    }
    // SAFETY: the shared object of the framework, used on the main thread.
    unsafe {
        let playing = MPNowPlayingInfoCenter::defaultCenter();
        if YAPPING.get() {
            playing.setPlaybackState(MPNowPlayingPlaybackState::Paused);
        } else {
            playing.setPlaybackState(MPNowPlayingPlaybackState::Playing);
        }
        playing.setPlaybackState(playback());
    }
}

/// A yap began or ended. Runs on the main thread.
pub fn yapping(on: bool) {
    if YAPPING.replace(on) && !on {
        ENDED.set(Some(Instant::now()));
    }
    if TAKEN.with_borrow(|taken| !taken.is_empty()) {
        // SAFETY: the shared object of the framework, used on the main thread.
        unsafe { MPNowPlayingInfoCenter::defaultCenter().setPlaybackState(playback()) };
    }
}

fn playback() -> MPNowPlayingPlaybackState {
    if YAPPING.get() {
        MPNowPlayingPlaybackState::Playing
    } else {
        MPNowPlayingPlaybackState::Paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_starts_a_yap_and_ends_one_and_a_bare_pause_only_ends_one() {
        assert!(counts(false, false, None));
        assert!(counts(false, true, None));
        assert!(counts(true, true, None));
        assert!(!counts(true, false, None));
    }

    #[test]
    fn a_tap_right_after_a_yap_starts_none_and_one_in_a_yap_always_goes_to_the_core() {
        let after = |ms| Some(Duration::from_millis(ms));
        assert!(!counts(false, false, after(0)));
        assert!(!counts(false, false, after(560)));
        assert!(counts(false, false, after(1000)));
        // The yap before ended a moment ago, and this one is to be a short one.
        for pause in [false, true] {
            assert!(counts(pause, true, after(1100)));
            assert!(counts(pause, true, after(560)));
        }
    }
}
