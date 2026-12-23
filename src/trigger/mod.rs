//! This directory holds the Bluetooth play/pause tap, the one trigger that runs inside the
//! process. It touches the core only through `Handle` (to toggle) and the event stream (to
//! release the earbud while `State::Off`, and grab it again on any other state). Compositor binds
//! need no code here: they run `taptoyap toggle` or `tap down|up`, and the core applies the
//! double-tap rule.
//! `trigger.bluetooth_tap` is live: the reader always runs and follows `Event::Config`; with the
//! key off it holds no earbud open (so none is grabbed), and turning it on again picks them up
//! at the next scan.
//!
//! The earbud reader is one thread. Every `TICK` it drains the event stream (the grab follows the
//! state), polls the open earbud nodes for a press, and every `RESCAN` lists `/dev/input` again,
//! so an earbud that connects later is picked up and one that left is dropped. A poll of one
//! directory a second is the whole hot-plug: no inotify watch, no second wake-up path, and a
//! reconnect is noticed within a second, which a person putting an earbud in cannot beat.
//!
//! While on, each earbud is grabbed exclusively (EVIOCGRAB), so the compositor never sees the tap
//! and no music plays or pauses. While off, the grab is released and the tap is music's again.
//! Which nodes count is decided in `evdev`, from sysfs alone: no other input device is opened.

mod evdev;

use crate::config::Config;
use crate::control::{Command, Reply};
use crate::core::Handle;
use crate::event::{Bus, Event, State};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long one wait for a press lasts: the latest a state change reaches the grab.
const TICK: Duration = Duration::from_millis(200);
/// How often `/dev/input` is listed again.
const RESCAN: Duration = Duration::from_secs(1);

/// Called once at start of `taptoyap run`, before the control socket serves. Must not block:
/// spawn a thread for any reading. The threads live as long as the process.
pub fn start(cfg: &Config, handle: &Handle, bus: &Bus) {
    spawn(
        handle,
        bus,
        cfg.trigger.bluetooth_tap,
        "/dev/input".into(),
        "/sys".into(),
        Box::new(grab),
    );
}

/// Grab or release a node: EVIOCGRAB, `_IOW('E', 0x90, int)`.
fn grab(file: &File, on: bool) -> io::Result<()> {
    const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
    // SAFETY: the fd is open for the call; EVIOCGRAB takes its flag as the third argument and
    // reads no memory.
    let r = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGRAB as _, usize::from(on)) };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

type Grab = Box<dyn FnMut(&File, bool) -> io::Result<()> + Send>;

struct Reader {
    dev_dir: PathBuf,
    sys: PathBuf,
    handle: Handle,
    bus: Bus,
    events: Receiver<Event>,
    on: bool,
    /// `trigger.bluetooth_tap` as applied: off, no earbud is open.
    tap: bool,
    /// `trigger.bluetooth_tap` as last configured; `tap` follows it once no yap is running.
    want: bool,
    /// A yap is listening or finishing.
    busy: bool,
    devices: Vec<(PathBuf, File)>,
    /// Nodes that would not open, so the error is shown once, not every second.
    failed: HashSet<PathBuf>,
    grab: Grab,
}

fn spawn(handle: &Handle, bus: &Bus, tap: bool, dev_dir: PathBuf, sys: PathBuf, grab: Grab) {
    // Subscribe before asking, so no state change falls between the two.
    let events = bus.subscribe();
    let on = match handle.status() {
        Reply::Ok(s) => s.state != State::Off,
        Reply::Err(_) => true,
    };
    let reader = Reader {
        dev_dir,
        sys,
        handle: handle.clone(),
        bus: bus.clone(),
        events,
        on,
        tap,
        want: tap,
        busy: false,
        devices: Vec::new(),
        failed: HashSet::new(),
        grab,
    };
    std::thread::spawn(move || reader.run());
}

impl Reader {
    fn run(mut self) {
        let mut scanned: Option<Instant> = None;
        loop {
            self.follow_state();
            if self.tap && scanned.is_none_or(|t| t.elapsed() >= RESCAN) {
                self.rescan();
                scanned = Some(Instant::now());
            }
            self.pump();
        }
    }

    fn error(&self, msg: String) {
        self.bus.publish(Event::Error(msg));
    }

    /// Release the earbuds when the app goes off, grab them again when it comes on. A reload that
    /// turns `trigger.bluetooth_tap` off waits for the yap in progress (the tap that ends it must
    /// not go to the music), then closes every earbud, which releases its grab; turned on again,
    /// the next scan finds them.
    fn follow_state(&mut self) {
        let mut on = self.on;
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::State(s) => {
                    on = s != State::Off;
                    self.busy = matches!(s, State::Listening | State::Finishing);
                }
                Event::Config(c) => self.want = c.trigger.bluetooth_tap,
                _ => {}
            }
        }
        if !self.busy {
            self.tap = self.want;
        }
        if !self.tap {
            self.devices.clear();
        }
        if on == self.on {
            return;
        }
        self.on = on;
        let mut errors = Vec::new();
        for (path, file) in &self.devices {
            if let Err(e) = (self.grab)(file, on) {
                errors.push(format!("earbud {}: grab {on}: {e}", path.display()));
            }
        }
        errors.into_iter().for_each(|e| self.error(e));
    }

    /// Pick up earbuds that appeared, forget ones that left.
    fn rescan(&mut self) {
        let now = evdev::earbuds(&self.dev_dir, &self.sys);
        self.devices.retain(|(p, _)| now.contains(p));
        self.failed.retain(|p| now.contains(p));
        for path in now {
            if self.devices.iter().any(|(p, _)| *p == path) {
                continue;
            }
            match self.open(&path) {
                Ok(file) => {
                    self.failed.remove(&path);
                    self.devices.push((path, file));
                }
                Err(e) => {
                    // A fresh node may not have its permission yet: try again next scan, say
                    // so once.
                    if self.failed.insert(path.clone()) {
                        self.error(format!("earbud {}: {e}", path.display()));
                    }
                }
            }
        }
    }

    fn open(&mut self, path: &Path) -> io::Result<File> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        if self.on {
            (self.grab)(&file, true)?;
        }
        Ok(file)
    }

    /// Wait up to one tick for a press on any earbud; a press while on toggles the yap.
    fn pump(&mut self) {
        let mut fds: Vec<libc::pollfd> = self
            .devices
            .iter()
            .map(|(_, f)| libc::pollfd {
                fd: f.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        // SAFETY: `fds` is a live slice of `fds.len()` pollfds; with none it is a plain sleep.
        unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                TICK.as_millis() as _,
            );
        }
        // A state change that came while waiting counts before this wake-up's presses do.
        self.follow_state();
        let mut taps = 0;
        let mut gone = Vec::new();
        for ((path, file), fd) in self.devices.iter().zip(&fds) {
            if fd.revents == 0 {
                continue;
            }
            let mut buf = [0u8; evdev::EVENT_SIZE * 16];
            loop {
                match (&*file).read(&mut buf) {
                    Ok(0) => {
                        gone.push(path.clone());
                        break;
                    }
                    Ok(n) => taps += evdev::presses(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        // The node went away (ENODEV): the next scan decides if it is back.
                        gone.push(path.clone());
                        break;
                    }
                }
            }
        }
        self.devices.retain(|(p, _)| !gone.contains(p));
        if self.on {
            for _ in 0..taps {
                // Posted and not waited for: the next tap must get its own time while the core still reads.
                self.handle.post(Command::Earbud);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::evdev::testing::{fake, scratch};
    use super::evdev::{PLAY, event_bytes};
    use super::*;
    use crate::capture::StubCapture;
    use crate::core::{self, GESTURE, Parts};
    use crate::transcribe::StubEngine;
    use crate::typing::Sink;
    use std::ffi::CString;
    use std::fs;
    use std::io::Write;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};

    const CEILING: Duration = Duration::from_secs(20);
    const MEDIA_ONLY: &str = "100 0 0 0";

    struct Null;
    impl Sink for Null {
        fn end(&mut self, _: &str) {}
    }

    struct Rig {
        dev: PathBuf,
        sys: PathBuf,
        bus: Bus,
        handle: Handle,
        events: Receiver<Event>,
        grabs: Arc<Mutex<Vec<bool>>>,
        /// The config file a reload reads.
        file: Arc<Mutex<String>>,
    }

    /// A core on the stub engine and the reader over a fake /dev/input and /sys.
    fn rig(name: &str) -> Rig {
        rig_with(name, Box::new(Null))
    }

    fn rig_with(name: &str, sink: Box<dyn Sink>) -> Rig {
        let root = scratch(name);
        let (dev, sys) = (root.join("dev"), root.join("sys"));
        fs::create_dir_all(&dev).unwrap();
        let bus = Bus::new();
        let events = bus.subscribe();
        // Stop on quiet off: only taps end a yap here.
        let text = "[engine]\nname = \"stub\"\n[audio]\nquiet_end = \"off\"\n";
        let file = Arc::new(Mutex::new(text.to_string()));
        let reread = file.clone();
        let (handle, _core) = core::spawn(
            Parts {
                config: Config::from_toml(text).unwrap(),
                load: Box::new(move || Config::from_toml(&reread.lock().unwrap())),
                build: Box::new(|_| {
                    Ok((
                        Box::new(StubEngine),
                        Box::new(StubCapture {
                            chunk_ms: 100,
                            pace: Duration::from_millis(5),
                            loud_chunks: 1000,
                        }),
                    ))
                }),
                sink,
            },
            bus.clone(),
        )
        .unwrap();
        Rig {
            dev,
            sys,
            bus,
            handle,
            events,
            grabs: Arc::default(),
            file,
        }
    }

    impl Rig {
        /// Start the reader; every grab it makes is logged, none touches a real device.
        fn start(&self) {
            let log = self.grabs.clone();
            spawn(
                &self.handle,
                &self.bus,
                true,
                self.dev.clone(),
                self.sys.clone(),
                Box::new(move |_, on| {
                    log.lock().unwrap().push(on);
                    Ok(())
                }),
            );
        }
    }

    /// A device node the reader can open: a FIFO, written through the returned end.
    fn plug(rig: &Rig, event: &str, bustype: &str) -> File {
        fake(&rig.sys, event, "AirPods Pro (AVRCP)", bustype, MEDIA_ONLY);
        let path = rig.dev.join(event);
        let c = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c` is a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap()
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < CEILING, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// One end for the whole wait: a yap that goes on sends events all the time.
    fn wait_state(rig: &Rig, want: State) {
        let end = Instant::now() + CEILING;
        while let Some(left) = end.checked_duration_since(Instant::now())
            && let Ok(e) = rig.events.recv_timeout(left)
        {
            if e == Event::State(want) {
                return;
            }
        }
        panic!("state never arrived: {want}");
    }

    fn count_fds_to(path: &Path) -> usize {
        fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| fs::read_link(e.path()).is_ok_and(|t| t == path))
            .count()
    }

    fn open_fds_to(path: &Path) -> bool {
        count_fds_to(path) > 0
    }

    #[test]
    fn a_bluetooth_tap_toggles_and_a_usb_device_is_never_opened() {
        let rig = rig("tap");
        let mut bt = plug(&rig, "event1", "0005");
        drop(plug(&rig, "event2", "0003")); // our own end closed: only the reader could hold it
        // A Bluetooth keyboard's Consumer Control node: play/pause, not named AVRCP.
        drop(plug(&rig, "event3", "0005"));
        fake(
            &rig.sys,
            "event3",
            "K380 Keyboard",
            "0005",
            "0 1000000000 0 0",
        );
        rig.start();
        until("the earbud is grabbed", || {
            *rig.grabs.lock().unwrap() == [true]
        });
        assert!(open_fds_to(&rig.dev.join("event1")));
        assert!(!open_fds_to(&rig.dev.join("event2")));
        assert!(!open_fds_to(&rig.dev.join("event3")));
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Listening);
        std::thread::sleep(GESTURE);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Idle);
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }

    /// Keeps the core busy at the end of a yap until it is let go.
    struct Busy(Sender<()>, Receiver<()>);

    impl Sink for Busy {
        fn end(&mut self, _: &str) {
            let _ = self.0.send(());
            let _ = self.1.recv();
        }
    }

    #[test]
    fn two_taps_made_while_the_core_is_busy_begin_a_yap_and_end_it() {
        let ((ending, ended), (let_go, go)) = (channel(), channel());
        let rig = rig_with("busy", Box::new(Busy(ending, go)));
        let mut bt = plug(&rig, "event1", "0005");
        rig.start();
        until("grabbed", || *rig.grabs.lock().unwrap() == [true]);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Listening);
        std::thread::sleep(GESTURE);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        ended.recv_timeout(CEILING).unwrap();
        // A tap this soon after the one that ended a yap is taken for that one told again. Both times are the
        // reader's, and it had read that one before the yap ended, so a slow machine only makes this longer.
        std::thread::sleep(GESTURE);
        // The core is busy with the first yap: tap, "okay", tap.
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        std::thread::sleep(3 * GESTURE);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        std::thread::sleep(3 * TICK);
        drop(let_go);
        wait_state(&rig, State::Listening);
        wait_state(&rig, State::Idle);
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_grab_follows_off_and_on() {
        let rig = rig("grab");
        let _bt = plug(&rig, "event1", "0005");
        rig.start();
        until("grabbed", || *rig.grabs.lock().unwrap() == [true]);
        rig.handle.send(Command::Off);
        until("released", || *rig.grabs.lock().unwrap() == [true, false]);
        rig.handle.send(Command::On);
        until("grabbed again", || {
            *rig.grabs.lock().unwrap() == [true, false, true]
        });
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_reload_turns_the_bluetooth_tap_off_and_on() {
        let rig = rig("reload");
        let mut bt = plug(&rig, "event1", "0005");
        let node = rig.dev.join("event1");
        rig.start();
        until("grabbed", || *rig.grabs.lock().unwrap() == [true]);
        let set = |tap: bool| {
            let mut f = rig.file.lock().unwrap();
            *f = format!("[engine]\nname = \"stub\"\n[trigger]\nbluetooth_tap = {tap}\n");
            drop(f);
            let _ = rig.handle.send(Command::Reload);
        };
        // The test's own end holds one descriptor; the reader's is the other.
        assert_eq!(count_fds_to(&node), 2);
        // Turned off mid-yap: the earbud stays, so its next tap can still end the yap.
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Listening);
        set(false);
        std::thread::sleep(2 * TICK);
        assert_eq!(count_fds_to(&node), 2);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Idle);
        // Then it is closed (closing releases the grab) and stays closed across scans.
        until("closed", || count_fds_to(&node) == 1);
        std::thread::sleep(RESCAN + TICK);
        assert_eq!(count_fds_to(&node), 1);
        set(true);
        until("grabbed again", || {
            *rig.grabs.lock().unwrap() == [true, true]
        });
        assert_eq!(count_fds_to(&node), 2);
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_device_that_appears_later_is_picked_up_and_grabbed() {
        let rig = rig("hotplug");
        rig.start();
        assert!(rig.grabs.lock().unwrap().is_empty());
        let mut bt = plug(&rig, "event7", "0005");
        until("grabbed", || *rig.grabs.lock().unwrap() == [true]);
        bt.write_all(&event_bytes(1, PLAY, 1)).unwrap();
        wait_state(&rig, State::Listening);
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }

    #[test]
    fn started_while_off_a_device_is_opened_but_not_grabbed_until_on() {
        let rig = rig("startoff");
        rig.handle.send(Command::Off);
        let _bt = plug(&rig, "event1", "0005");
        rig.start();
        until("opened", || open_fds_to(&rig.dev.join("event1")));
        assert!(rig.grabs.lock().unwrap().is_empty());
        rig.handle.send(Command::On);
        until("grabbed", || *rig.grabs.lock().unwrap() == [true]);
        fs::remove_dir_all(rig.dev.parent().unwrap()).unwrap();
    }
}
