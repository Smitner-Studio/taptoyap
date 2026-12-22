//! The microphone, behind the `Capture` seam: an input Audio Queue, which converts whatever the
//! device records to the engine's format itself, and the list of input devices.
//!
//! macOS asks the person before an app hears anything, once, and hands over silence until they
//! say yes. So nothing is opened before that answer is known: a yap without it is an error that
//! says where to give it.

use super::bundled;
use crate::capture::{Capture, CaptureGuard, SAMPLE_RATE};
use crate::core::AudioTx;
use crate::{Error, Result};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_audio_toolbox::{
    AudioQueueAllocateBuffer, AudioQueueBuffer, AudioQueueBufferRef, AudioQueueDispose,
    AudioQueueEnqueueBuffer, AudioQueueNewInput, AudioQueueRef, AudioQueueSetProperty,
    AudioQueueStart, kAudioQueueProperty_CurrentDevice,
};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, kAudioDevicePropertyDeviceIsRunningSomewhere,
    kAudioDevicePropertyDeviceUID, kAudioDevicePropertyStreams, kAudioDevicePropertyTransportType,
    kAudioDeviceTransportTypeBluetooth, kAudioDeviceTransportTypeBluetoothLE,
    kAudioDeviceTransportTypeBuiltIn, kAudioHardwarePropertyDefaultInputDevice,
    kAudioHardwarePropertyDefaultOutputDevice, kAudioHardwarePropertyDevices,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectSystemObject,
};
use objc2_core_audio_types::{
    AudioStreamBasicDescription, AudioStreamPacketDescription, AudioTimeStamp,
    kAudioFormatFlagsNativeFloatPacked, kAudioFormatLinearPCM,
};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_foundation::{NSError, NSString, ns_string};
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};

/// How the core, and this file, begin an error that kept a yap from being heard.
const PREFIX: &str = "capture:";
const SAMPLE: u32 = size_of::<f32>() as u32;
/// 20 ms, as on Linux.
const BUFFER: u32 = SAMPLE_RATE / 50 * SAMPLE;
/// Buffers in flight: 80 ms, so a busy moment drops nothing.
const BUFFERS: usize = 4;

/// The earbud tap is on: see `own`.
pub static TAPPED: AtomicBool = AtomicBool::new(false);

pub struct Microphone {
    /// An input device's UID (`audio.source`); unset is the system default, which the queue
    /// follows when it changes.
    pub source: Option<String>,
}

/// Where the queue's thread hands its buffers.
struct Feed {
    tx: AudioTx,
    live: AtomicBool,
}

impl Feed {
    /// An earbud switching to call mode delivers digital silence before real audio: it is
    /// dropped, so the core hears nothing until the device really captures.
    fn push(&self, samples: &[f32]) {
        if !self.live.load(Ordering::Relaxed) {
            if samples.iter().all(|s| *s == 0.0) {
                return;
            }
            self.live.store(true, Ordering::Relaxed);
        }
        self.tx.send(samples.to_vec());
    }
}

/// What the queue put in `buffer`.
///
/// # Safety
/// `buffer` holds f32 samples, as an input queue of this format fills it.
unsafe fn samples(buffer: &AudioQueueBuffer) -> &[f32] {
    // SAFETY: the caller's promise; the queue aligns its buffers for any sample format.
    unsafe {
        std::slice::from_raw_parts(
            buffer.mAudioData.as_ptr().cast(),
            (buffer.mAudioDataByteSize / SAMPLE) as usize,
        )
    }
}

/// A queue and what its callback reads, which must outlive it.
struct Recording {
    queue: AudioQueueRef,
    _feed: Box<Feed>,
}

impl Drop for Recording {
    fn drop(&mut self) {
        // SAFETY: the queue is live until here. An immediate dispose is synchronous: no callback
        // runs after it, so the feed can go.
        unsafe { AudioQueueDispose(self.queue, true) };
        unmute();
    }
}

unsafe extern "C-unwind" fn recorded(
    feed: *mut c_void,
    queue: AudioQueueRef,
    buffer: AudioQueueBufferRef,
    _: NonNull<AudioTimeStamp>,
    _: u32,
    _: *const AudioStreamPacketDescription,
) {
    // SAFETY: `feed` is the `Feed` its `Recording` keeps until the queue is disposed of, and the
    // queue hands over a filled buffer of the f32 samples it was asked for, ours until enqueued.
    unsafe {
        (*feed.cast::<Feed>()).push(samples(&*buffer));
        AudioQueueEnqueueBuffer(queue, buffer, 0, null());
    }
}

impl Capture for Microphone {
    fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
        allowed()?;
        // Here, not on the thread below: the last yap to start is the one a tap ends.
        end_on_tap(tx.clone());
        let source = self.source.clone();
        let source = source.or_else(|| TAPPED.load(Ordering::Relaxed).then(own).flatten());
        let (guard, stopped) = channel::<()>();
        // An earbud takes a second or two to change to call mode, and the core waits for this
        // call before it shows a yap: the device opens on a thread of its own. Its queue lives
        // there until the guard, the sender, is dropped.
        std::thread::spawn(move || match record(source, tx.clone()) {
            Ok(_recording) => drop(stopped.recv()),
            Err(e) => tx.fail(e.to_string()),
        });
        Ok(Box::new(Open(guard)))
    }
}

/// Dropping it ends the recording.
struct Open(#[expect(dead_code)] Sender<()>);

impl CaptureGuard for Open {}

/// Have a tap of an earbud end the yap `tx` records for. While an app records, macOS makes that tap
/// a mute gesture, and refuses it with a banner in an app that takes none. It comes from the earbud
/// alone, never from the keyboard's play key.
fn end_on_tap(tx: AudioTx) {
    let Some(app) = audio_application() else {
        return;
    };
    // Observing the mute is what opts the app in; with the handler alone macOS refuses the tap. It
    // counts only once `app` exists. The name is spelled out: macOS 13 has no such symbol.
    static OBSERVED: Once = Once::new();
    OBSERVED.call_once(|| {
        let name = ns_string!("AVAudioApplicationInputMuteStateChangeNotification");
        let ignored = block2::RcBlock::new(|_: NonNull<AnyObject>| {});
        // SAFETY: the method takes a name, an object, no queue, and a block given the notification,
        // which it copies. The observer it returns is kept by the center, for good.
        let _: *mut AnyObject = unsafe {
            let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
            msg_send![center, addObserverForName: name, object: app, queue: null_mut::<AnyObject>(), usingBlock: &*ignored]
        };
    });
    let gesture = block2::RcBlock::new(move |mute: Bool| {
        if mute.as_bool() {
            tx.end();
        }
        // Yes, it was done; a no would refuse the tap.
        Bool::YES
    });
    // SAFETY: the method takes a block given a BOOL that returns one, which it copies and may call
    // on any thread (the sender in it is `Sync`), and an error to fill in, which may be null. The
    // block stays for the next recording to replace: by then its yap is over.
    let _: Bool = unsafe {
        msg_send![app, setInputMuteStateChangeHandler: &*gesture, error: null_mut::<*mut NSError>()]
    };
    unmute();
}

/// The tap that ended a yap left the app muted, by macOS's account: take that back, or the next
/// yap hears nothing. macOS refuses this without a handler.
fn unmute() {
    if let Some(app) = audio_application().filter(|&app| muted(app)) {
        // SAFETY: the method takes a BOOL and an error to fill in, which may be null.
        let _: Bool =
            unsafe { msg_send![app, setInputMuted: false, error: null_mut::<*mut NSError>()] };
    }
}

fn muted(app: &AnyObject) -> bool {
    // SAFETY: the getter takes nothing and returns a BOOL.
    unsafe { msg_send![app, isInputMuted] }
}

/// What macOS keeps of this app's audio; none before macOS 14.
fn audio_application() -> Option<&'static AnyObject> {
    let class = AnyClass::get(c"AVAudioApplication")?;
    // SAFETY: the method takes nothing and returns the one instance, which is never freed.
    unsafe { msg_send![class, sharedInstance] }
}

/// Start the queue, on the device `source` names or the default one.
fn record(source: Option<String>, tx: AudioTx) -> Result<Recording> {
    let format = AudioStreamBasicDescription {
        mSampleRate: SAMPLE_RATE.into(),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagsNativeFloatPacked,
        mBytesPerPacket: SAMPLE,
        mFramesPerPacket: 1,
        mBytesPerFrame: SAMPLE,
        mChannelsPerFrame: 1,
        mBitsPerChannel: SAMPLE * 8,
        mReserved: 0,
    };
    let feed = Box::new(Feed {
        tx,
        live: AtomicBool::new(false),
    });
    let mut queue: AudioQueueRef = null_mut();
    // SAFETY: the pointers are valid for the call; the feed outlives the queue (`Recording`).
    check("open the microphone", unsafe {
        AudioQueueNewInput(
            NonNull::from(&format),
            Some(recorded),
            (&raw const *feed).cast_mut().cast(),
            None,
            None,
            0,
            NonNull::from(&mut queue),
        )
    })?;
    let recording = Recording { queue, _feed: feed };
    if let Some(uid) = source {
        let uid = CFString::from_str(&uid);
        let value: *const CFString = &*uid;
        // SAFETY: the property takes a CFStringRef, which `value` holds for the call.
        check(&format!("use the microphone {uid}"), unsafe {
            AudioQueueSetProperty(
                queue,
                kAudioQueueProperty_CurrentDevice,
                NonNull::from(&value).cast(),
                size_of_val(&value) as u32,
            )
        })?;
    }
    for _ in 0..BUFFERS {
        let mut buffer: AudioQueueBufferRef = null_mut();
        // SAFETY: the queue is live and owns the buffer it allocates.
        check("open the microphone", unsafe {
            match AudioQueueAllocateBuffer(queue, BUFFER, NonNull::from(&mut buffer)) {
                0 => AudioQueueEnqueueBuffer(queue, buffer, 0, null()),
                status => status,
            }
        })?;
    }
    // SAFETY: the queue is live; no start time means now.
    check("start the microphone", unsafe {
        AudioQueueStart(queue, null())
    })?;
    Ok(recording)
}

fn check(what: &str, status: i32) -> Result<()> {
    match status {
        0 => Ok(()),
        code => Err(Error::new(format!("macOS could not {what} (error {code})"))),
    }
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

/// Whether the person has said no, which only they can change, in System Settings.
pub fn refused() -> bool {
    !matches!(answer(), 0 | 3)
}

/// The person's answer so far, an `AVAuthorizationStatus`: 0 not asked, 3 yes, else no.
fn answer() -> isize {
    // SAFETY: a constant of the framework, set before any of our code runs; the method takes a
    // media type and returns an NSInteger.
    unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio] }
}

/// Have macOS ask for the microphone, if it never has, and wait for the answer: asked at the
/// start, so the first yap is not cut off by a question. Not on the main thread.
pub fn ask() {
    if answer() != 0 {
        return;
    }
    let (tx, rx) = channel();
    let answered = block2::RcBlock::new(move |_: Bool| {
        let _ = tx.send(());
    });
    // SAFETY: the method takes a media type and a block given a BOOL, which it copies.
    let () = unsafe {
        msg_send![class!(AVCaptureDevice), requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*answered]
    };
    let _ = rx.recv();
}

/// What the pop-up says of an error that kept a yap from being heard; other errors are not its
/// business.
pub fn problem(error: &str) -> Option<&'static str> {
    if !error.starts_with(PREFIX) {
        return None;
    }
    Some(match answer() {
        3 if error.contains("could not") => "Can't open the microphone",
        3 => "The microphone is silent",
        _ => "Allow the microphone first",
    })
}

/// Whether the person let this app hear the microphone.
fn allowed() -> Result<()> {
    let why = match answer() {
        3 => return Ok(()),
        0 if bundled() => "answer macOS's question about the microphone, then start again",
        0 => "open Tap to Yap.app: macOS gives the microphone to an app",
        _ => "allow the microphone in System Settings, Privacy & Security",
    };
    Err(Error::new(format!("{PREFIX} {why}")))
}

/// The input devices, as (UID, name): the UID is what `audio.source` holds. Listing them opens
/// none, so it needs no permission.
pub fn sources() -> Vec<(String, String)> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let global = kAudioObjectPropertyScopeGlobal;
    ids(system, kAudioHardwarePropertyDevices, global)
        .into_iter()
        .filter(|&device| records(device))
        .filter_map(|device| {
            let uid = text(device, kAudioDevicePropertyDeviceUID)?;
            let name = text(device, kAudioObjectPropertyName).unwrap_or_else(|| uid.clone());
            Some((uid, name))
        })
        .collect()
}

fn records(device: AudioObjectID) -> bool {
    let streams = kAudioDevicePropertyStreams;
    !ids(device, streams, kAudioObjectPropertyScopeInput).is_empty()
}

/// The Mac's own microphone, where the default one is an earbud's. An earbud whose microphone is
/// open is in a call: its tap is then the call's mute, which macOS answers with a notice and a chime
/// that no app can turn off, and stays so for seconds after. With another microphone the tap is play
/// or pause, all through a yap.
fn own() -> Option<String> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    if !bluetooth(one(system, kAudioHardwarePropertyDefaultInputDevice)?) {
        return None;
    }
    let devices = kAudioHardwarePropertyDevices;
    ids(system, devices, kAudioObjectPropertyScopeGlobal)
        .into_iter()
        .filter(|&device| records(device))
        .find(|&device| {
            one(device, kAudioDevicePropertyTransportType) == Some(kAudioDeviceTransportTypeBuiltIn)
        })
        .and_then(|device| text(device, kAudioDevicePropertyDeviceUID))
}

/// Whether sound goes to a Bluetooth device, as it does with an earbud in use, and, unless the play
/// control is `held` already, nothing plays there.
pub fn earbud_out(held: bool) -> bool {
    let system = kAudioObjectSystemObject as AudioObjectID;
    one(system, kAudioHardwarePropertyDefaultOutputDevice).is_some_and(|out| {
        let idle = || one(out, kAudioDevicePropertyDeviceIsRunningSomewhere) == Some(0);
        bluetooth(out) && (held || idle())
    })
}

fn bluetooth(device: AudioObjectID) -> bool {
    one(device, kAudioDevicePropertyTransportType).is_some_and(|by| {
        [
            kAudioDeviceTransportTypeBluetooth,
            kAudioDeviceTransportTypeBluetoothLE,
        ]
        .contains(&by)
    })
}

/// A property that is one u32, as an object id is.
fn one(object: AudioObjectID, selector: u32) -> Option<u32> {
    let global = kAudioObjectPropertyScopeGlobal;
    ids(object, selector, global).first().copied()
}

fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    }
}

/// A property that is a list of object ids; empty on any error.
fn ids(object: AudioObjectID, selector: u32, scope: u32) -> Vec<AudioObjectID> {
    let address = address(selector, scope);
    let mut bytes = 0u32;
    // SAFETY: the pointers are valid for the call.
    let sized = unsafe {
        AudioObjectGetPropertyDataSize(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut bytes),
        )
    };
    let mut list = vec![0; bytes as usize / size_of::<AudioObjectID>()];
    if sized != 0 || list.is_empty() {
        return Vec::new();
    }
    // SAFETY: `list` has room for the `bytes` it says it has.
    let got = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut bytes),
            NonNull::from(&mut list[..]).cast(),
        )
    };
    list.truncate(bytes as usize / size_of::<AudioObjectID>());
    if got == 0 { list } else { Vec::new() }
}

/// A property that is a string.
fn text(object: AudioObjectID, selector: u32) -> Option<String> {
    let address = address(selector, kAudioObjectPropertyScopeGlobal);
    let mut value: *mut CFString = null_mut();
    let mut bytes = size_of_val(&value) as u32;
    // SAFETY: both properties asked for here are a CFStringRef, which fits `value`.
    let got = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            0,
            null(),
            NonNull::from(&mut bytes),
            NonNull::from(&mut value).cast(),
        )
    };
    let value = NonNull::new(value).filter(|_| got == 0)?;
    // SAFETY: the caller of these properties owns the string it is given.
    Some(unsafe { CFRetained::from_raw(value) }.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::core::{Handle, Parts, spawn};
    use crate::event::{Bus, Event};
    use crate::typing::StdoutSink;
    use std::sync::mpsc::Receiver;

    /// Buffers as a queue fills them, through the feed its callback uses.
    struct Queued(Vec<Vec<f32>>);
    struct Nothing;
    impl CaptureGuard for Nothing {}

    /// The core on the stub engine and this capture, and its events.
    fn hearing(
        capture: impl Fn() -> Box<dyn Capture> + Send + 'static,
    ) -> (Handle, Receiver<Event>) {
        let stub = r#"engine.name = "stub""#;
        let parts = Parts {
            config: Config::from_toml(stub).unwrap(),
            load: Box::new(|| Ok(Config::default())),
            build: Box::new(move |cfg| Ok((crate::transcribe::build(cfg)?, capture()))),
            sink: Box::new(StdoutSink),
        };
        let bus = Bus::new();
        let events = bus.subscribe();
        (spawn(parts, bus).unwrap().0, events)
    }

    impl Capture for Queued {
        fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
            let live = AtomicBool::new(false);
            let feed = Feed { tx, live };
            for audio in &mut self.0 {
                let bytes = (audio.len() * size_of::<f32>()) as u32;
                let buffer = AudioQueueBuffer {
                    mAudioDataBytesCapacity: bytes,
                    mAudioData: NonNull::from(&mut audio[..]).cast(),
                    mAudioDataByteSize: bytes,
                    mUserData: null_mut(),
                    mPacketDescriptionCapacity: 0,
                    mPacketDescriptions: null_mut(),
                    mPacketDescriptionCount: 0,
                };
                // SAFETY: the buffer describes `audio`, which is f32 and outlives it.
                feed.push(unsafe { samples(&buffer) });
            }
            Ok(Box::new(Nothing))
        }
    }

    #[test]
    fn the_core_hears_nothing_until_the_device_captures_and_then_every_sample() {
        let chunk = |sample: f32| vec![sample; 320];
        // The silence of an earbud changing mode, the first sound, a pause, sound again.
        let heard = [0.0, 0.0, 0.25, 0.0, 0.5].map(chunk).to_vec();
        let (handle, events) = hearing(move || Box::new(Queued(heard.clone())));
        handle.toggle();
        let levels: Vec<f32> = events
            .iter()
            .filter_map(|e| match e {
                Event::Level(level) => Some(level),
                _ => None,
            })
            .take(3)
            .collect();
        assert_eq!(levels, [0.25, 0.0, 0.5]);
    }

    /// Records nothing, and takes the tap as a recording does.
    struct Tapped;
    impl Capture for Tapped {
        fn start(&mut self, tx: AudioTx) -> Result<Box<dyn CaptureGuard>> {
            end_on_tap(tx);
            Ok(Box::new(Nothing))
        }
    }

    #[test]
    fn a_tap_ends_the_yap_starts_none_and_leaves_the_next_one_unmuted() {
        let Some(app) = audio_application() else {
            return; // before macOS 14
        };
        // Muting by hand calls the handler as the gesture does. It does not prove that macOS lets
        // the gesture through: that hangs on the observer in `end_on_tap`, and only the system log
        // shows it, as `PrefersBluetoothAccessoryMutingMacOS, value: 1` for this process.
        let tap = || -> bool {
            // SAFETY: as in `unmute`.
            unsafe { msg_send![app, setInputMuted: true, error: null_mut::<*mut NSError>()] }
        };
        let (handle, _events) = hearing(|| Box::new(Tapped));
        let listening =
            |reply: crate::control::Reply| reply.to_string().contains("state=listening");
        for _ in 0..2 {
            assert!(listening(handle.toggle()));
            assert!(!muted(app));
            assert!(tap() && muted(app));
            assert!(!listening(handle.status()));
        }
        // One more, with no yap to end.
        assert!(tap());
        assert!(!listening(handle.status()));
        unmute();
        assert!(!muted(app));
    }

    #[test]
    fn every_input_device_has_an_id_and_a_name() {
        // How many there are is the machine's; a build machine may have none.
        for (uid, name) in sources() {
            assert!(!uid.is_empty() && !name.is_empty());
        }
        // The Mac's own stands in for an earbud's, and for nothing else.
        let system = kAudioObjectSystemObject as AudioObjectID;
        let default = one(system, kAudioHardwarePropertyDefaultInputDevice);
        let own = own();
        assert!(own.is_none() || default.is_some_and(bluetooth));
        assert!(own.is_none_or(|own| sources().iter().any(|(uid, _)| *uid == own)));
    }
}
