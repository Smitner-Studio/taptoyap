//! The earbud tap. macOS hands a tap to one app, the one that is "now playing", as a play or pause
//! command that says when and not from where (`MPRemoteCommandEvent`): an earbud, a headset's
//! button and the keyboard's play key are alike. The play key is no trigger, so this one is off
//! until chosen, and then Tap to Yap claims that role only while sound goes to a Bluetooth device
//! and nothing plays (`microphone::earbud_out`). An app that starts to play afterwards takes it
//! over. A yap counts as playing and the wait for one as paused, so a bare pause (an earbud taken
//! out of the ear sends one) ends a yap and never starts one. Otherwise nothing is held, and the
//! tap and the key are the music's.

use super::microphone::earbud_out;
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

type Taken = (Retained<MPRemoteCommand>, Retained<AnyObject>);

thread_local! {
    /// The commands taken and what they were given to; the main thread's.
    static TAKEN: RefCell<Vec<Taken>> = const { RefCell::new(Vec::new()) };
    static YAPPING: Cell<bool> = const { Cell::new(false) };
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
            // Each command with the state it does nothing in.
            for (command, idle_in) in [
                (center.togglePlayPauseCommand(), None),
                (center.playCommand(), Some(true)),
                (center.pauseCommand(), Some(false)),
            ] {
                let handle = handle.clone();
                let tapped = block2::RcBlock::new(move |_: NonNull<MPRemoteCommandEvent>| {
                    // Asked again: the earbud may be gone since the last look.
                    if idle_in != Some(YAPPING.get()) && earbud_out(true) {
                        handle.post(Command::Toggle);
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

/// A yap began or ended. Runs on the main thread.
pub fn yapping(on: bool) {
    YAPPING.set(on);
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
