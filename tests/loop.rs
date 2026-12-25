//! The loop end to end with the stub engine and stub capture: toggle and status over a real
//! socket, auto-end on quiet, off and on, reload, the yap's text reaching the sink once.

use std::ops::Range;
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taptoyap::capture::StubCapture;
use taptoyap::config::Config;
use taptoyap::control::{self, Command, Reply};
use taptoyap::core::{self, Handle, Parts};
use taptoyap::event::{Bus, Event, State};
use taptoyap::transcribe::{Engine, Said, StubEngine};
use taptoyap::typing::Sink;

#[derive(Clone, Default)]
struct Collect(Arc<Mutex<Vec<String>>>);

impl Sink for Collect {
    fn end(&mut self, text: &str) {
        self.0.lock().unwrap().push(format!("<end:{text}>"));
    }
}

const CEILING: Duration = Duration::from_secs(20);

/// The "file" a reload re-reads: a config text the test can change.
type File = Arc<Mutex<String>>;

fn text(extra: &str) -> String {
    format!("[engine]\nname = \"stub\"\n{extra}\n[sounds]\nclicks = false\n")
}

fn start(file_text: &str, loud: usize) -> (Handle, Receiver<Event>, Collect, File) {
    let file: File = Arc::new(Mutex::new(file_text.to_string()));
    let bus = Bus::new();
    let sink = Collect::default();
    let reader = file.clone();
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::from_toml(file_text).unwrap(),
            load: Box::new(move || Config::from_toml(&reader.lock().unwrap())),
            build: Box::new(move |_| {
                Ok((
                    Box::new(StubEngine),
                    Box::new(StubCapture {
                        chunk_ms: 100,
                        pace: Duration::from_millis(5),
                        loud_chunks: loud,
                    }),
                ))
            }),
            sink: Box::new(sink.clone()),
        },
        bus.clone(),
    )
    .unwrap();
    let events = bus.subscribe(); // first frame: the current state
    (handle, events, sink, file)
}

/// One end for the whole wait: a yap that goes on sends events all the time.
fn wait_for(events: &Receiver<Event>, mut want: impl FnMut(&Event) -> bool) -> Event {
    let end = Instant::now() + CEILING;
    while let Some(left) = end.checked_duration_since(Instant::now())
        && let Ok(e) = events.recv_timeout(left)
    {
        if want(&e) {
            return e;
        }
    }
    panic!("event never arrived");
}

fn state_of(reply: Reply) -> State {
    match reply {
        Reply::Ok(s) => s.state,
        Reply::Err(e) => panic!("{e}"),
    }
}

/// Tap to end the yap, as a person does: once the gesture that began it is over.
fn tap_to_end(handle: &Handle) -> State {
    std::thread::sleep(core::GESTURE);
    state_of(handle.toggle())
}

fn temp_socket(name: &str) -> PathBuf {
    let dir = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join(format!("taptoyap-test-{}-{name}.sock", std::process::id()))
}

#[test]
fn toggle_and_status_over_the_socket() {
    let (handle, events, sink, _) = start(&text(""), 1000);
    assert_eq!(events.recv().unwrap(), Event::State(State::Idle)); // consistent first frame
    let path = temp_socket("toggle");
    let listener = control::bind(&path).unwrap();
    std::thread::spawn(move || control::serve(listener, handle));

    let ask = |c| {
        control::request(&path, c)
            .unwrap()
            .expect("an instance answers")
    };
    let state = |c| ask(c).split(' ').nth(1).unwrap().to_string();
    assert_eq!(state(Command::Status), "state=idle");
    assert_eq!(state(Command::Toggle), "state=listening");
    // The preview shows the words as they come; none is typed before the yap ends.
    wait_for(&events, |e| matches!(e, Event::Words(_)));
    assert!(sink.0.lock().unwrap().is_empty());
    let s = ask(Command::Status);
    assert!(s.starts_with("ok state=listening elapsed_ms="), "{s}");
    assert!(s.ends_with(" engine=stub words=0 skipped=0"), "{s}");
    std::thread::sleep(core::GESTURE);
    assert_eq!(state(Command::Toggle), "state=idle");

    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(typed[0].starts_with("<end:word1 word2 word3"), "{typed:?}");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn status_says_that_the_earbud_tap_is_wanted_on_macos_until_the_app_is_off() {
    let says = |reply: Reply| reply.to_string().contains(" earbud=on");
    let wanted = "[trigger]\nbluetooth_tap = true";
    let (handle, _events, _, _) = start(&text(wanted), 1000);
    assert_eq!(says(handle.status()), cfg!(target_os = "macos"));
    assert!(!says(handle.send(Command::Off)));
    let (handle, _events, _, _) = start(&text("[trigger]\nbluetooth_tap = false"), 1000);
    assert!(!says(handle.status()));
}

/// A stand-in instance in a fresh runtime directory. It takes one command and hands its line to
/// the test; it answers `reply` only if the test sends on the returned sender, and just closes
/// if that sender is dropped. Returns the directory (`XDG_RUNTIME_DIR` for a client), the line
/// and the sender.
fn stand_in(name: &str, reply: &'static str) -> (PathBuf, Receiver<String>, Sender<()>) {
    use std::io::{BufRead, BufReader, Write};
    let dir = std::env::temp_dir().join(format!("taptoyap-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let listener = UnixListener::bind(dir.join("taptoyap.sock")).unwrap();
    let (line_tx, line_rx) = channel();
    let (release, released) = channel();
    std::thread::spawn(move || {
        let (conn, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&conn).read_line(&mut line).unwrap();
        line_tx.send(line).unwrap();
        if released.recv().is_ok() {
            let _ = writeln!(&conn, "{reply}");
        }
    });
    (dir, line_rx, release)
}

/// Wait for `child` to end within the hang ceiling; a child still running is killed and fails
/// the test.
#[cfg(target_os = "linux")]
fn ends_in_time(child: &mut std::process::Child) -> std::process::ExitStatus {
    let start = std::time::Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if start.elapsed() > CEILING {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the client was still waiting after {CEILING:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_bind_verb_sends_and_goes_without_waiting_for_the_reply() {
    // The instance takes the command and answers nothing until the test lets it: a core that is
    // busy with the yap's final reading.
    let (dir, line, release) = stand_in("bind-goes", "ok state=idle elapsed_ms=0 engine=stub");
    let mut client = std::process::Command::new(env!("CARGO_BIN_EXE_taptoyap"))
        .args(["tap", "down"])
        .env("XDG_RUNTIME_DIR", &dir)
        .spawn()
        .unwrap();
    let status = ends_in_time(&mut client);
    assert!(status.success(), "{status}");
    let sent = line.recv_timeout(CEILING).unwrap();
    assert!(sent.starts_with("tap down "), "{sent:?}");
    drop(release);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_verb_run_in_a_terminal_still_prints_the_reply() {
    let (dir, line, release) = stand_in("verb-prints", "ok state=idle elapsed_ms=0 engine=stub");
    release.send(()).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_taptoyap"))
        .arg("status")
        .env("XDG_RUNTIME_DIR", &dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "ok state=idle elapsed_ms=0 engine=stub\n"
    );
    assert_eq!(line.recv_timeout(CEILING).unwrap().trim(), "status");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_on_an_x11_desktop_and_a_key_with_no_app_running_say_why_they_end() {
    let dir = std::env::temp_dir().join(format!("taptoyap-x11-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (verb, why) in [
        ("run", "needs Wayland"),
        ("open", "needs Wayland"),
        ("toggle", "is not running"),
    ] {
        // No session bus: the notification goes nowhere, and never to the desk of whoever runs this.
        let mut start = std::process::Command::new(env!("CARGO_BIN_EXE_taptoyap"))
            .arg(verb)
            .env("DISPLAY", ":7")
            .env("XDG_RUNTIME_DIR", &dir)
            .env("XDG_CONFIG_HOME", &dir)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        assert!(!ends_in_time(&mut start).success(), "{verb}");
        let mut said = String::new();
        std::io::Read::read_to_string(&mut start.stderr.take().unwrap(), &mut said).unwrap();
        assert!(said.contains(why), "{verb}: {said}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `taptoyap read` on the stub engine, with `clip` on its stdin and no instance to ask.
fn read(clip: &[u8]) -> std::process::Output {
    use std::io::Write;
    use std::process::{Command, Stdio};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("taptoyap-read-{}-{n}", std::process::id()));
    std::fs::create_dir_all(dir.join("taptoyap")).unwrap();
    std::fs::write(dir.join("taptoyap/config.toml"), text("")).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_taptoyap"))
        .arg("read")
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_RUNTIME_DIR", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(clip).unwrap();
    let out = child.wait_with_output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    out
}

#[test]
fn read_writes_the_words_of_a_recording_with_no_app_running() {
    let clip = |rate, chunks: &[Vec<Vec<f32>>]| {
        let samples = chunks.concat().concat();
        let pcm: Vec<i16> = samples.iter().map(|s| (s * 32767.0) as i16).collect();
        taptoyap::capture::wav(rate, &pcm)
    };
    let out = read(&clip(16_000, &[room(400), voice(1000), room(800)]));
    assert!(out.status.success(), "{out:?}");
    let words = String::from_utf8(out.stdout).unwrap();
    assert!(
        words.starts_with("word1 word2 ") && words.ends_with('\n'),
        "{words}"
    );
    // Nobody speaks: no words, and that is no failure.
    let out = read(&clip(16_000, &[room(2000)]));
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    for wrong in [clip(44_100, &[voice(1000)]), b"an mp3".to_vec()] {
        let out = read(&wrong);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        let said = String::from_utf8(out.stderr).unwrap();
        assert!(said.contains("16 kHz mono"), "{said}");
    }
}

#[test]
fn a_second_instance_in_one_process_is_refused() {
    let path = temp_socket("twice");
    let _held = control::lock(&path).unwrap();
    assert!(control::lock(&path).is_err());
    drop(_held);
    let _ = std::fs::remove_file(path.with_extension("lock"));
}

/// Not a test: the other process of `the_newest_instance_replaces_the_one_running`, which runs
/// this one by name. It takes the lock and holds it until it is ended.
#[test]
#[ignore]
fn lock_holder_child() {
    let path = PathBuf::from(std::env::var("TAPTOYAP_TEST_SOCKET").unwrap());
    let _held = control::lock(&path).unwrap();
    println!("held");
    std::thread::sleep(CEILING * 3);
}

#[cfg(target_os = "linux")]
#[test]
fn the_newest_instance_replaces_the_one_running() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command as Process, Stdio};
    let path = temp_socket("newest");
    let mut old = Process::new(std::env::current_exe().unwrap())
        .args(["lock_holder_child", "--exact", "--ignored", "--nocapture"])
        .env("TAPTOYAP_TEST_SOCKET", &path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(old.stdout.take().unwrap()).lines();
    while lines.next().unwrap().unwrap() != "held" {}
    let _new = control::lock(&path).unwrap();
    let ended = old.wait().unwrap();
    assert!(
        !ended.success(),
        "the old instance should have been ended: {ended}"
    );
    drop(_new);
    let _ = std::fs::remove_file(path.with_extension("lock"));
}

#[test]
fn quiet_ends_the_yap() {
    let (handle, events, sink, _) = start(&text("[audio]\nquiet_end = 0.5\n"), 6);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(&events, |e| *e == Event::State(State::Listening));
    wait_for(&events, |e| *e == Event::State(State::Idle));
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(typed[0].starts_with("<end:word1 word2 word3"), "{typed:?}");
}

#[test]
fn quiet_off_only_a_tap_stops() {
    let (handle, events, _sink, _) = start(&text("[audio]\nquiet_end = \"off\"\n"), 1);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    // Seconds of silence far past the default 6 s of audio: still listening.
    wait_for(
        &events,
        |e| matches!(e, Event::Elapsed(t) if *t >= Duration::from_secs(8)),
    );
    assert_eq!(state_of(handle.status()), State::Listening);
    assert_eq!(tap_to_end(&handle), State::Idle);
}

#[test]
fn the_launcher_only_shows_the_settings_panel_and_the_tray_toggles_it() {
    let (handle, events, _sink, _) = start(&text(""), 1000);
    // `taptoyap open` sends `settings` to an instance whose panel may already be open: the event
    // it makes never asks for a close, which only the tray's `settings toggle` does.
    for (cmd, toggle) in [
        (Command::Settings, false),
        (Command::Settings, false),
        (Command::SettingsToggle, true),
    ] {
        assert!(matches!(handle.send(cmd), Reply::Ok(_)));
        let want = Event::Settings { toggle };
        assert_eq!(
            wait_for(&events, |e| matches!(e, Event::Settings { .. })),
            want
        );
    }
}

#[test]
fn off_ignores_the_toggle_and_says_so_and_on_restores_it() {
    let (handle, events, _sink, _) = start(&text(""), 1000);
    assert_eq!(state_of(handle.send(Command::Off)), State::Off);
    assert_eq!(state_of(handle.toggle()), State::Off);
    let off = |e: &Event| matches!(e, Event::Unheard(say) if say.contains("off"));
    wait_for(&events, off);
    // Two taps on Super can come by chance, and are told nothing.
    for at in [1000, 1150] {
        handle.send(Command::TapDown(at));
        handle.send(Command::TapUp(at + 50));
    }
    assert_eq!(state_of(handle.send(Command::On)), State::Idle);
    assert!(!events.try_iter().any(|e| off(&e)));
    assert_eq!(state_of(handle.toggle()), State::Listening);
    // Off during a yap ends it first.
    assert_eq!(state_of(handle.send(Command::Off)), State::Off);
    wait_for(&events, |e| *e == Event::State(State::Off));
}

#[test]
fn the_tap_verbs_start_with_two_taps_and_end_with_one() {
    let (handle, _events, _sink, _) = start(&text("[audio]\nquiet_end = \"off\"\n"), 1);
    // Stamps, not arrival times, decide: each tap is a press of 50 ms, 150 ms after the last.
    let tap = |h: &Handle, at: u64| {
        h.send(Command::TapDown(at));
        h.send(Command::TapUp(at + 50))
    };
    assert_eq!(state_of(tap(&handle, 1000)), State::Idle);
    assert_eq!(state_of(tap(&handle, 1150)), State::Listening);
    // A third press at once is still that gesture, whatever its stamp; the next tap ends the yap.
    assert_eq!(state_of(tap(&handle, 1300)), State::Listening);
    std::thread::sleep(core::GESTURE);
    assert_eq!(state_of(tap(&handle, 1700)), State::Idle);
}

/// Keeps the core busy at the end of a yap, as a long final reading does, until it is let go.
struct Busy {
    ending: Sender<String>,
    go: Receiver<()>,
}

impl Sink for Busy {
    fn end(&mut self, text: &str) {
        let _ = self.ending.send(text.into());
        let _ = self.go.recv();
    }
}

/// A core that is busy at the end of each yap: its text arrives when that begins, and it lasts until the sender is dropped.
fn busy(quiet_end: &str, loud: usize) -> (Handle, Receiver<Event>, Receiver<String>, Sender<()>) {
    let ((ending, ended), (let_go, go)) = (channel(), channel());
    let config = text(&format!("[audio]\nquiet_end = {quiet_end}"));
    let bus = Bus::new();
    let parts = Parts {
        config: Config::from_toml(&config).unwrap(),
        load: Box::new(move || Config::from_toml(&config)),
        build: Box::new(move |_| {
            Ok((
                Box::new(StubEngine),
                Box::new(StubCapture {
                    chunk_ms: 100,
                    pace: Duration::from_millis(5),
                    loud_chunks: loud,
                }),
            ))
        }),
        sink: Box::new(Busy { ending, go }),
    };
    let (handle, _join) = core::spawn(parts, bus.clone()).unwrap();
    (handle, bus.subscribe(), ended, let_go)
}

#[test]
fn a_press_while_a_yap_is_read_is_for_that_one_if_it_ended_by_itself_and_else_for_the_next() {
    let toggle = |handle: &Handle| handle.post(Command::Toggle);
    let earbud = |handle: &Handle| handle.post(Command::Earbud);
    let super_twice = |handle: &Handle| {
        for at in [1000, 1150] {
            handle.post(Command::TapDown(at));
            handle.post(Command::TapUp(at + 50));
        }
    };
    let presses: [fn(&Handle); 3] = [toggle, earbud, super_twice];
    for press in presses {
        let (handle, events, ended, let_go) = busy("0.5", 6);
        handle.toggle();
        let typed = ended.recv_timeout(CEILING).unwrap();
        assert!(typed.starts_with("word1 word2 word3"), "{typed}");
        press(&handle);
        drop(let_go);
        let reply = handle.status().to_string();
        assert!(reply.starts_with("ok state=idle"), "{reply}");
        let began = |e: &Event| *e == Event::State(State::Listening);
        assert_eq!(events.try_iter().filter(began).count(), 1);
        assert!(ended.try_recv().is_err(), "a second text");
        // Once it is through, a press begins the next.
        assert_eq!(state_of(handle.toggle()), State::Listening);
    }
    for press in presses {
        let (handle, events, ended, let_go) = busy("\"off\"", 1000);
        handle.toggle();
        wait_for(&events, |e| matches!(e, Event::Words(_)));
        std::thread::sleep(core::GESTURE);
        handle.post(Command::Toggle);
        ended.recv_timeout(CEILING).unwrap();
        // Sooner than that it is one tap of an earbud, told once more.
        std::thread::sleep(core::GESTURE);
        press(&handle);
        drop(let_go);
        assert_eq!(state_of(handle.status()), State::Listening);
    }
}

#[test]
fn a_whole_yap_that_queued_behind_a_busy_core_does_not_stay_open() {
    let (handle, events, ended, let_go) = busy("\"off\"", 1000);
    handle.toggle();
    wait_for(&events, |e| matches!(e, Event::Words(_)));
    std::thread::sleep(core::GESTURE);
    handle.post(Command::Toggle);
    ended.recv_timeout(CEILING).unwrap();
    // The core is busy. One tap begins the next yap, and one half a second later ends it; both wait.
    handle.post(Command::Toggle);
    std::thread::sleep(Duration::from_millis(500));
    handle.post(Command::Toggle);
    std::thread::sleep(Duration::from_millis(1500));
    drop(let_go);
    assert_eq!(state_of(handle.status()), State::Idle);
}

#[test]
fn an_earbuds_tap_that_is_told_four_times_ends_the_yap_and_begins_none() {
    let (handle, events, _, _) = start(&text("[audio]\nquiet_end = \"off\""), 1000);
    handle.send(Command::Earbud);
    wait_for(&events, |e| matches!(e, Event::Words(_)));
    std::thread::sleep(core::GESTURE);
    for _ in 0..4 {
        handle.post(Command::Earbud);
    }
    assert_eq!(state_of(handle.status()), State::Idle);
    // The next tap a person makes is one; and a key right after the end always was.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state_of(handle.send(Command::Earbud)), State::Listening);
    assert_eq!(tap_to_end(&handle), State::Idle);
    assert_eq!(state_of(handle.toggle()), State::Listening);
}

/// Is muted by the earbud it records with in the moment it begins.
struct Muted;

impl taptoyap::capture::Capture for Muted {
    fn start(
        &mut self,
        tx: taptoyap::core::AudioTx,
    ) -> taptoyap::Result<Box<dyn taptoyap::capture::CaptureGuard>> {
        struct Guard;
        impl taptoyap::capture::CaptureGuard for Guard {}
        tx.end();
        Ok(Box::new(Guard))
    }
}

#[test]
fn a_mute_ends_the_yap_at_once_since_it_would_go_on_deaf() {
    let parts = Parts {
        config: Config::from_toml(&text("")).unwrap(),
        load: Box::new(|| Config::from_toml(&text(""))),
        build: Box::new(|_| Ok((Box::new(StubEngine), Box::new(Muted)))),
        sink: Box::new(Collect::default()),
    };
    let (handle, _join) = core::spawn(parts, Bus::new()).unwrap();
    assert_eq!(state_of(handle.toggle()), State::Listening);
    assert_eq!(state_of(handle.status()), State::Idle);
}

#[test]
fn the_tap_verbs_do_nothing_while_super_double_tap_is_off_and_count_again_when_on() {
    let off = text("[trigger]\nsuper_double_tap = false\n");
    let (handle, _events, _sink, file) = start(&off, 1);
    let tap = |h: &Handle, at: u64| {
        h.send(Command::TapDown(at));
        h.send(Command::TapUp(at + 50))
    };
    tap(&handle, 1000);
    assert_eq!(state_of(tap(&handle, 1150)), State::Idle);
    *file.lock().unwrap() = text("");
    handle.send(Command::Reload);
    tap(&handle, 5000);
    assert_eq!(state_of(tap(&handle, 5150)), State::Listening);
}

/// Sends its chunks once, a few ms apart, then goes silent without ending (a stalled device), or
/// with `go_on` repeats the last one until the yap ends.
struct Scripted {
    chunks: Vec<Vec<f32>>,
    go_on: bool,
}

impl taptoyap::capture::Capture for Scripted {
    fn start(
        &mut self,
        tx: taptoyap::core::AudioTx,
    ) -> taptoyap::Result<Box<dyn taptoyap::capture::CaptureGuard>> {
        struct Guard(Arc<AtomicBool>);
        impl taptoyap::capture::CaptureGuard for Guard {}
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let (chunks, go_on) = (self.chunks.clone(), self.go_on);
        let ended = Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        std::thread::spawn(move || {
            let last = chunks.last().cloned().unwrap_or_default();
            for c in chunks {
                tx.send(c);
                std::thread::sleep(Duration::from_millis(5));
            }
            while go_on && !stop.load(Ordering::Relaxed) {
                tx.send(last.clone());
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Ok(Box::new(Guard(ended)))
    }
}

/// A core listening to `chunks`, which `go_on` repeats until the yap ends. `engine` makes the
/// engine each time the core builds one.
fn scripted(
    engine: impl Fn(usize) -> Box<dyn Engine> + Send + 'static,
    chunks: Vec<Vec<f32>>,
    go_on: bool,
) -> (Handle, Receiver<Event>, Collect) {
    scripted_with("", engine, chunks, go_on)
}

/// The same with these lines in the config.
fn scripted_with(
    extra: &'static str,
    engine: impl Fn(usize) -> Box<dyn Engine> + Send + 'static,
    chunks: Vec<Vec<f32>>,
    go_on: bool,
) -> (Handle, Receiver<Event>, Collect) {
    let bus = Bus::new();
    let sink = Collect::default();
    let built = AtomicUsize::new(0);
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::from_toml(&text(extra)).unwrap(),
            load: Box::new(move || Config::from_toml(&text(extra))),
            build: Box::new(move |_| {
                let engine = engine(built.fetch_add(1, Ordering::Relaxed));
                let chunks = chunks.clone();
                Ok((engine, Box::new(Scripted { chunks, go_on })))
            }),
            sink: Box::new(sink.clone()),
        },
        bus.clone(),
    )
    .unwrap();
    (handle, bus.subscribe(), sink)
}

#[test]
fn a_stalled_capture_ends_the_yap_with_an_error() {
    let (handle, events, _) = scripted(|_| Box::new(StubEngine), vec![vec![0.1; 320]; 3], false);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    let Event::Error(msg) = wait_for(&events, |e| matches!(e, Event::Error(_))) else {
        unreachable!()
    };
    assert!(msg.contains("no audio"), "{msg}");
    assert_eq!(failed(&events), "The microphone is silent");
    wait_for(&events, |e| *e == Event::State(State::Idle));
}

/// A yap of these chunks with the clicks on, so that its first 0.3 s are no speech to the judge, ended by `end`
/// once all of them were heard: what was typed, and the events until the core is at rest.
fn short_yap(chunks: Vec<Vec<f32>>, end: Command) -> (Vec<String>, Vec<Event>) {
    let config = "[engine]\nname = \"stub\"\n[sounds]\nclicks = true\n";
    let (bus, sink) = (Bus::new(), Collect::default());
    let all = Duration::from_millis(20 * chunks.len() as u64);
    let parts = Parts {
        config: Config::from_toml(config).unwrap(),
        load: Box::new(move || Config::from_toml(config)),
        build: Box::new(move |_| {
            let chunks = chunks.clone();
            let go_on = true;
            Ok((Box::new(StubEngine), Box::new(Scripted { chunks, go_on })))
        }),
        sink: Box::new(sink.clone()),
    };
    let (handle, _join) = core::spawn(parts, bus.clone()).unwrap();
    let events = bus.subscribe();
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(&events, |e| matches!(e, Event::Elapsed(d) if *d >= all));
    std::thread::sleep(core::GESTURE);
    handle.send(end);
    let typed = sink.0.lock().unwrap().clone();
    (typed, events.try_iter().collect())
}

#[test]
fn a_yap_that_ends_by_itself_without_words_says_so_too() {
    let (handle, events, sink) = scripted(|_| Box::new(StubEngine), room(20), true);
    handle.toggle();
    let mut wrong = false;
    wait_for(&events, |e| {
        wrong |= matches!(e, Event::Error(_) | Event::Failed(_));
        *e == Event::Unheard(core::UNHEARD)
    });
    assert!(!wrong);
    assert_eq!(state_of(handle.status()), State::Idle);
    assert!(sink.0.lock().unwrap().is_empty());
}

#[test]
fn a_forgotten_yap_with_the_quiet_end_off_ends_once_and_types_what_was_said() {
    let off = "[audio]\nquiet_end = \"off\"";
    // Then ten seconds of an empty room at a time.
    let said = [room(300), voice(1500)].concat().concat();
    let sound = [said, room(10_000).concat()];
    let (handle, events, sink) = scripted_with(off, |_| Box::new(StubEngine), sound.into(), true);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    let mut heard = Duration::ZERO;
    wait_for(&events, |e| {
        if let Event::Elapsed(t) = e {
            heard = *t;
        }
        *e == Event::State(State::Finishing)
    });
    wait_for(&events, |e| *e == Event::State(State::Idle));
    assert!((600..=615).contains(&heard.as_secs()), "{heard:?}");
    assert_eq!(sink.0.lock().unwrap().len(), 1);
    assert_eq!(state_of(handle.status()), State::Idle);
}

#[test]
fn a_yap_with_next_to_no_voice_types_nothing_and_says_so_without_an_error() {
    for chunks in [room(500), [room(60), voice(60), room(300)].concat()] {
        let (typed, events) = short_yap(chunks, Command::Toggle);
        assert!(typed.is_empty(), "{typed:?}");
        assert!(events.contains(&Event::Unheard(core::UNHEARD)));
        let wrong = |e: &Event| matches!(e, Event::Error(_) | Event::Failed(_));
        assert!(!events.iter().any(wrong), "{events:?}");
    }
    // Whoever switches the app off asked for no words.
    let (_, events) = short_yap(room(500), Command::Off);
    assert!(!events.iter().any(|e| matches!(e, Event::Unheard(_))));
}

#[test]
fn a_yap_ended_before_any_sound_came_was_too_short_and_only_a_long_one_is_a_failure() {
    // A microphone that is still opening: it has neither sound nor a reason to give.
    let (handle, events, sink) = scripted(|_| Box::new(StubEngine), Vec::new(), false);
    let wrong = |e: &Event| matches!(e, Event::Error(_) | Event::Failed(_));
    let calm = |e: &Event| matches!(e, Event::Unheard(_));
    let short = Event::Unheard("Too short to hear");
    handle.toggle();
    assert_eq!(tap_to_end(&handle), State::Idle);
    let told: Vec<Event> = events.try_iter().collect();
    assert!(told.contains(&short), "{told:?}");
    assert!(!told.iter().any(wrong), "{told:?}");

    handle.toggle();
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(tap_to_end(&handle), State::Idle);
    let told: Vec<Event> = events.try_iter().collect();
    assert!(!told.iter().any(calm), "{told:?}");
    let failed = Event::Failed("No sound came from the microphone".into());
    assert_eq!(told.iter().filter(|e| **e == failed).count(), 1, "{told:?}");
    assert!(told.iter().any(|e| matches!(e, Event::Error(_))));
    assert!(sink.0.lock().unwrap().is_empty());
}

/// What the pop-up is told of a yap that failed.
fn failed(events: &Receiver<Event>) -> String {
    match wait_for(events, |e| matches!(e, Event::Failed(_))) {
        Event::Failed(say) => say,
        _ => unreachable!(),
    }
}

/// A microphone that hands over its chunks and then breaks, or with none never opens.
struct Broken(Vec<Vec<f32>>, taptoyap::Error);

impl taptoyap::capture::Capture for Broken {
    fn start(
        &mut self,
        tx: taptoyap::core::AudioTx,
    ) -> taptoyap::Result<Box<dyn taptoyap::capture::CaptureGuard>> {
        struct Guard;
        impl taptoyap::capture::CaptureGuard for Guard {}
        if self.0.is_empty() {
            return Err(self.1.clone());
        }
        for chunk in &self.0 {
            tx.send(chunk.clone());
        }
        tx.fail(self.1.clone());
        Ok(Box::new(Guard))
    }
}

/// A core whose microphone is `Broken`; from the second build on there is no engine either.
fn broken(chunks: Vec<Vec<f32>>, why: taptoyap::Error) -> (Handle, Receiver<Event>, Collect) {
    let (bus, sink, built) = (Bus::new(), Collect::default(), AtomicUsize::new(0));
    let parts = Parts {
        config: Config::from_toml(&text("")).unwrap(),
        load: Box::new(|| Config::from_toml(&text("[audio]\nsource = \"another\""))),
        build: Box::new(move |_| match built.fetch_add(1, Ordering::Relaxed) {
            0 => Ok((
                Box::new(StubEngine),
                Box::new(Broken(chunks.clone(), why.clone())),
            )),
            _ => Err(taptoyap::Error::new("engine: the exact reason")),
        }),
        sink: Box::new(sink.clone()),
    };
    let (handle, _join) = core::spawn(parts, bus.clone()).unwrap();
    (handle, bus.subscribe(), sink)
}

#[test]
fn whatever_keeps_a_yap_from_starting_is_told_plainly_and_logged_exactly() {
    let exact = |events: &Receiver<Event>, want: &str| {
        wait_for(events, |e| matches!(e, Event::Error(m) if m == want));
    };
    let told = taptoyap::Error::new("capture: no such file").say("The tool is missing");
    let untold = taptoyap::Error::new("capture: no such file");
    for (why, say) in [
        (told, "The tool is missing"),
        (untold, "Can't open the microphone"),
    ] {
        let (handle, events, sink) = broken(Vec::new(), why);
        let Reply::Err(reply) = handle.toggle() else {
            panic!("a yap without a microphone")
        };
        assert_eq!(reply, "capture: no such file");
        exact(&events, "capture: no such file");
        assert_eq!(failed(&events), say);
        assert_eq!(state_of(handle.status()), State::Idle);
        // "Hear me" in the settings is told the same.
        handle.hear(true);
        assert_eq!(failed(&events), say);
        // The next yap finds no engine: the same road.
        assert!(matches!(handle.send(Command::Reload), Reply::Err(_)));
        assert!(matches!(handle.toggle(), Reply::Err(_)));
        assert_eq!(failed(&events), "The speech engine did not start");
        assert!(sink.0.lock().unwrap().is_empty());
    }
}

#[test]
fn a_microphone_that_breaks_is_told_and_the_words_so_far_are_typed() {
    let why = taptoyap::Error::new("the stream ended").say("The microphone stopped");
    for (chunks, typed) in [
        ([room(300), voice(1500)].concat(), true),
        (room(300), false),
    ] {
        let (handle, events, sink) = broken(chunks, why.clone());
        handle.toggle();
        wait_for(
            &events,
            |e| matches!(e, Event::Error(m) if m == "capture: the stream ended"),
        );
        assert_eq!(failed(&events), "The microphone stopped");
        wait_for(&events, |e| *e == Event::State(State::Idle));
        assert_eq!(!sink.0.lock().unwrap().is_empty(), typed);
        // It was told why; that nothing was heard is no news.
        handle.status();
        let unheard = |e: Event| matches!(e, Event::Unheard(_));
        assert!(!events.try_iter().any(unheard));
    }
}

#[test]
fn reload_applies_a_valid_file_and_keeps_the_old_on_an_invalid_one() {
    let (handle, events, _sink, file) = start(&text("[audio]\nquiet_end = \"off\"\n"), 3);
    *file.lock().unwrap() = text("[audio]\nquiet_end = 0.5\n");
    assert!(matches!(handle.send(Command::Reload), Reply::Ok(_)));
    let Event::Config(cfg) = wait_for(&events, |e| matches!(e, Event::Config(_))) else {
        unreachable!()
    };
    assert_eq!(cfg.audio.quiet_end.secs(), Some(0.5));
    // The new quiet_end applies to the next yap at once: it ends on its own.
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(&events, |e| *e == Event::State(State::Listening));
    wait_for(&events, |e| *e == Event::State(State::Idle));

    *file.lock().unwrap() = text("[audio]\nquiet_end = -1\n");
    let Reply::Err(msg) = handle.send(Command::Reload) else {
        panic!("an invalid file must be refused")
    };
    assert!(msg.contains("quiet_end"), "{msg}");
    wait_for(&events, |e| matches!(e, Event::Error(_)));
    assert!(matches!(handle.status(), Reply::Ok(_)));
}

#[test]
fn a_change_to_the_words_file_builds_the_engine_again_at_the_next_yap() {
    let dir = std::env::temp_dir().join(format!("taptoyap-loop-words-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let builds = Arc::new(AtomicUsize::new(0));
    let (counted, reader) = (builds.clone(), path.clone());
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::default(),
            load: Box::new(move || Config::load(&reader)),
            build: Box::new(move |_| {
                counted.fetch_add(1, Ordering::Relaxed);
                Ok((Box::new(StubEngine), Box::new(StubCapture::default())))
            }),
            sink: Box::new(Collect::default()),
        },
        Bus::new(),
    )
    .unwrap();
    std::fs::write(dir.join("words.jsonl"), "{\"term\":\"Smitner\"}\n").unwrap();
    assert!(matches!(handle.send(Command::Reload), Reply::Ok(_)));
    assert_eq!(state_of(handle.toggle()), State::Listening);
    assert_eq!(builds.load(Ordering::Relaxed), 2);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// How many times the core builds an engine when `before` is the config at start, then `after`
/// (and `words`, a words.jsonl, if given) is reloaded and a yap begins. The build at spawn counts.
fn builds_after_reload(before: &str, after: &str, words: Option<&str>) -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "taptoyap-loop-rebuild-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    std::fs::write(&path, before).unwrap();
    let builds = Arc::new(AtomicUsize::new(0));
    let (counted, reader) = (builds.clone(), path.clone());
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::load(&path).unwrap(),
            load: Box::new(move || Config::load(&reader)),
            build: Box::new(move |_| {
                counted.fetch_add(1, Ordering::Relaxed);
                Ok((Box::new(StubEngine), Box::new(StubCapture::default())))
            }),
            sink: Box::new(Collect::default()),
        },
        Bus::new(),
    )
    .unwrap();
    std::fs::write(&path, after).unwrap();
    if let Some(words) = words {
        std::fs::write(dir.join("words.jsonl"), words).unwrap();
    }
    assert!(matches!(handle.send(Command::Reload), Reply::Ok(_)));
    assert_eq!(state_of(handle.toggle()), State::Listening);
    std::fs::remove_dir_all(&dir).unwrap();
    builds.load(Ordering::Relaxed)
}

#[test]
fn a_reload_builds_the_engine_again_only_when_the_change_can_reach_it() {
    const WORDS: &str = "{\"term\":\"Smitner\"}\n";
    const TIDY: &str = "[tidy]\non = true\n[endpoint]\n\
                        url = \"http://127.0.0.1:1/v1\"\nmodel = \"m\"\n";
    let whisper = "[engine]\nname = \"whisper\"\n";
    let parakeet = "[engine]\nname = \"parakeet\"\n";
    let endpoint = |port: u16| {
        format!(
            "[engine]\nname = \"endpoint\"\n[endpoint]\n\
             url = \"http://127.0.0.1:{port}/v1\"\nmodel = \"m\"\n"
        )
    };
    // A local engine never reads the endpoint: only the tidy-up does, and that is rebuilt anyway.
    assert_eq!(
        builds_after_reload(whisper, &format!("{whisper}{TIDY}"), None),
        1
    );
    assert_eq!(
        builds_after_reload(parakeet, &format!("{parakeet}{TIDY}"), None),
        1
    );
    // The words are Whisper's prompt: Parakeet takes none.
    assert_eq!(builds_after_reload(whisper, whisper, Some(WORDS)), 2);
    assert_eq!(builds_after_reload(parakeet, parakeet, Some(WORDS)), 1);
    // The endpoint engine reads both, and so does a change to the engine's own keys.
    assert_eq!(builds_after_reload(&endpoint(1), &endpoint(2), None), 2);
    assert_eq!(
        builds_after_reload(&endpoint(1), &endpoint(1), Some(WORDS)),
        2
    );
    let other_model = "[engine]\nname = \"whisper\"\nmodel = \"/elsewhere.gguf\"\n";
    assert_eq!(builds_after_reload(whisper, other_model, None), 2);
    assert_eq!(builds_after_reload(whisper, parakeet, None), 2);
}

#[test]
fn a_tidy_up_that_fails_keeps_the_words_as_heard() {
    let extra = "[tidy]\non = true\n[endpoint]\nurl = \"http://127.0.0.1:1/v1\"\nmodel = \"m\"\n[audio]\nquiet_end = 0.5\n";
    let (handle, events, sink, _) = start(&text(extra), 8);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(
        &events,
        |e| matches!(e, Event::Error(m) if m.starts_with("tidy")),
    );
    wait_for(&events, |e| *e == Event::State(State::Idle));
    // The endpoint is a closed port (the tidy-up is only asked about yaps of four words or more):
    // it fails and the words as heard are typed.
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(
        typed[0].starts_with("<end:word1 word2 word3 word4"),
        "{typed:?}"
    );
}

#[test]
fn the_capture_started_event_comes_with_the_first_sound_and_once() {
    let (handle, events, _sink, _) = start(&text("[audio]\nquiet_end = \"off\"\n"), 3);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    let mut seen = 0;
    wait_for(&events, |e| {
        seen += usize::from(*e == Event::CaptureStarted);
        matches!(e, Event::Elapsed(t) if *t >= Duration::from_secs(1))
    });
    assert_eq!(seen, 1);
    assert_eq!(tap_to_end(&handle), State::Idle);
}

#[test]
fn the_click_guard_is_not_speech_but_the_engine_still_hears_it() {
    // Clicks on (the default): the first 300 ms after the first sound are not judged as speech,
    // yet all of them are read. A room chunk, eight of tone and the tick's length kept after the
    // last of it (the pause that seals the phrase is cut) are 10 chunks of a tenth of a second,
    // a word to every two. The quiet does not end the yap: its audio comes faster than the clock.
    let long = "[engine]\nname = \"stub\"\n[audio]\nquiet_end = \"off\"\n";
    let (handle, events, sink, _) = start(long, 8);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(
        &events,
        |e| matches!(e, Event::Elapsed(t) if *t >= Duration::from_millis(1500)),
    );
    assert_eq!(tap_to_end(&handle), State::Idle);
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(typed[0].starts_with("<end:word1 "), "{typed:?}");
    assert!(typed[0].ends_with(" word5>"), "{typed:?}");
}

/// Tone and room in 20 ms chunks, like the microphone's.
fn chunks(ms: usize, amp: f32, step: f32) -> Vec<Vec<f32>> {
    (0..ms / 20)
        .map(|c| {
            (0..320)
                .map(|i| amp * ((c * 320 + i) as f32 * step).sin())
                .collect()
        })
        .collect()
}

fn voice(ms: usize) -> Vec<Vec<f32>> {
    chunks(ms, 0.14, 0.3)
}

/// Reads a yap as the stub does, and hears none of it before it is over, as a server engine does.
struct Whole;

impl Engine for Whole {
    fn name(&self) -> &str {
        "whole"
    }
    fn read(&mut self, piece: &[f32]) -> taptoyap::Result<String> {
        StubEngine.read(piece)
    }
}

#[test]
fn an_engine_that_hears_no_phrases_shows_no_preview_and_types_the_reading_once() {
    let chunks: Vec<Vec<f32>> = [room(300), voice(1000), room(800), voice(2000)].concat();
    let (handle, events, sink) = scripted(|_| Box::new(Whole), chunks, true);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    let mut previews = 0;
    let mut count = |e: &Event| {
        if matches!(e, Event::Words(w) if !w.sure.is_empty() || !w.tentative.is_empty()) {
            previews += 1;
        }
    };
    wait_for(&events, |e| {
        count(e);
        matches!(e, Event::Elapsed(d) if *d >= Duration::from_secs(3))
    });
    assert_eq!(tap_to_end(&handle), State::Idle);
    events.try_iter().for_each(|e| count(&e));
    assert_eq!(previews, 0);
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    assert!(typed[0].starts_with("<end:word1 word2"), "{typed:?}");
}

/// Reads the yap in parts and calls a sound by how loud it is, in hundredths, or soft. Keeps the length of each read, and none for the
/// moment it is told that the yap is over.
struct Names(Arc<Mutex<Vec<Option<usize>>>>);

impl Engine for Names {
    fn name(&self) -> &str {
        "names"
    }
    fn in_parts(&self) -> bool {
        true
    }
    fn pieces(&self, sound: &[f32], _: &[Range<usize>]) -> Vec<Vec<f32>> {
        self.0.lock().unwrap().push(None);
        vec![sound.to_vec()]
    }
    fn read(&mut self, piece: &[f32]) -> taptoyap::Result<String> {
        self.0.lock().unwrap().push(Some(piece.len()));
        let (mut names, mut loudest) = (Vec::new(), 0.0f32);
        for block in piece.chunks(320).chain([&[0.0][..]]) {
            let peak = block.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
            if peak > 0.0015 {
                loudest = loudest.max(peak);
            } else if loudest > 0.0 {
                names.push(if loudest < 0.05 {
                    "soft".to_string()
                } else {
                    (loudest * 100.0).round().to_string()
                });
                loudest = 0.0;
            }
        }
        Ok(names.join(" "))
    }
}

/// What is typed of a yap of these sounds, and what `Names` kept.
fn typed_of(sound: &[Vec<f32>]) -> (Vec<String>, Vec<Option<usize>>) {
    let sound: Vec<Vec<f32>> = sound.chunks(5).map(|five| five.concat()).collect();
    let reads = Arc::new(Mutex::new(Vec::new()));
    let log = reads.clone();
    let engine = move |_: usize| -> Box<dyn Engine> { Box::new(Names(log.clone())) };
    let (handle, events, sink) = scripted(engine, sound, true);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(&events, |e| *e == Event::State(State::Finishing));
    wait_for(&events, |e| *e == Event::State(State::Idle));
    let typed = sink.0.lock().unwrap().clone();
    let reads = reads.lock().unwrap().clone();
    (typed, reads)
}

#[test]
fn a_last_word_too_soft_for_the_judge_is_read_after_35_s_without_a_pause() {
    // 26 sounds of 1 s with 0.3 s between: the first pause of half a second is at 33.8 s.
    let mut sound = room(300);
    for name in 10..36 {
        sound.extend(chunks(1000, name as f32 / 100.0, 0.3));
        sound.extend(room(300));
    }
    sound.extend(room(1400));
    sound.extend(chunks(400, 0.002, 0.3));
    sound.extend(room(300));
    let names: Vec<String> = (10..36).map(|name| name.to_string()).collect();
    let (typed, _) = typed_of(&sound);
    assert_eq!(typed, [format!("<end:{} soft>", names.join(" "))]);
}

#[test]
fn a_yap_whose_last_part_was_over_before_its_end_is_read_once() {
    // 11 sounds of 1 s with 0.8 s between: the pause after the last, at 19.3 s, ends the part, and then the yap.
    let mut sound = room(300);
    for name in 10..21 {
        sound.extend(chunks(1000, name as f32 / 100.0, 0.3));
        sound.extend(room(800));
    }
    let names: Vec<String> = (10..21).map(|name| name.to_string()).collect();
    let (typed, reads) = typed_of(&sound);
    assert_eq!(typed, [format!("<end:{}>", names.join(" "))]);
    assert_eq!(reads.iter().flatten().count(), 1, "{reads:?}");
}

#[test]
fn a_long_yap_is_read_in_parts_while_it_goes_on_and_each_word_is_typed_once() {
    // 30 sounds of 1 s, each louder than the one before, with 0.8 s between: 54 s.
    let mut sound = room(300);
    for name in 10..40 {
        sound.extend(chunks(1000, name as f32 / 100.0, 0.3));
        sound.extend(room(800));
    }
    let names: Vec<String> = (10..40).map(|name| name.to_string()).collect();
    let (typed, reads) = typed_of(&sound);
    assert_eq!(typed, [format!("<end:{}>", names.join(" "))]);
    let over = reads.iter().position(Option::is_none).unwrap();
    assert_eq!((over, reads.len()), (2, 4), "two parts, then the end");
    assert!(reads.iter().flatten().all(|len| *len < 25 * 16_000));
}

#[test]
fn the_judge_says_talking_for_speech_and_not_for_the_room_though_no_words_show() {
    let chunks: Vec<Vec<f32>> = [room(400), voice(1000), room(800)].concat();
    let (handle, events, _) = scripted(|_| Box::new(Whole), chunks, false);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    let mut at = Duration::ZERO;
    wait_for(&events, |e| {
        if let Event::Elapsed(d) = e {
            at = *d;
        }
        *e == Event::Talking
    });
    assert!(
        at >= Duration::from_millis(400),
        "talking at {at:?}, in the room's hush"
    );
}

fn room(ms: usize) -> Vec<Vec<f32>> {
    chunks(ms, 0.001, 1.7)
}

/// How a model that has gone wrong fails.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    /// Out of memory: an error.
    Fails,
    /// Takes its thread down.
    Dies,
    /// Never answers (a GPU driver stall).
    Hangs,
}

/// Reads as the stub does until `broken` is set, then fails as `fault` says.
struct Breaks {
    broken: Arc<AtomicBool>,
    fault: Fault,
}

impl Breaks {
    fn fail(&self) -> taptoyap::Result<()> {
        if self.broken.load(Ordering::Relaxed) {
            match self.fault {
                Fault::Dies => panic!("the model is gone"),
                Fault::Hangs => loop {
                    std::thread::park();
                },
                Fault::Fails => return Err(taptoyap::Error::new("out of memory")),
            }
        }
        Ok(())
    }
}

impl Engine for Breaks {
    fn name(&self) -> &str {
        "breaks"
    }
    fn read(&mut self, piece: &[f32]) -> taptoyap::Result<String> {
        self.fail()?;
        StubEngine.read(piece)
    }
    fn hear(&mut self, phrase: &[f32]) -> taptoyap::Result<Said> {
        self.fail()?;
        StubEngine.hear(phrase)
    }
}

/// A yap of two phrases, the second still being spoken, whose final reading cannot be made (the
/// model fails, dies with its thread or hangs): the words the pop-up showed are typed (a hung one
/// within a bound), the failure is said, and a model that died or hung is built again for the
/// next yap.
fn breaks_at_the_end(fault: Fault) {
    let broken = Arc::new(AtomicBool::new(false));
    let flag = broken.clone();
    let builds = Arc::new(AtomicUsize::new(0));
    let counted = builds.clone();
    let chunks: Vec<Vec<f32>> = [room(300), voice(500), room(800), voice(1000)].concat();
    let engine = move |n: usize| -> Box<dyn Engine> {
        counted.fetch_add(1, Ordering::Relaxed);
        match n {
            0 => Box::new(Breaks {
                broken: flag.clone(),
                fault,
            }),
            _ => Box::new(StubEngine),
        }
    };
    let (handle, events, sink) = scripted(engine, chunks, true);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    // The first phrase is sure, and then the open one has a guess.
    let mut sure = String::new();
    wait_for(&events, |e| {
        if let Event::Words(w) = e {
            if !w.sure.is_empty() {
                sure = w
                    .sure
                    .iter()
                    .map(|x| x.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            return !sure.is_empty() && !w.tentative.is_empty();
        }
        false
    });
    broken.store(true, Ordering::Relaxed);
    // A toggle that never comes back is the hang this guards against.
    let (done, back) = std::sync::mpsc::channel();
    let stopper = handle.clone();
    std::thread::sleep(core::GESTURE);
    std::thread::spawn(move || done.send(stopper.toggle()));
    let reply = back
        .recv_timeout(Duration::from_secs(90))
        .expect("the core hangs on the final reading");
    assert_eq!(state_of(reply), State::Idle);
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "{typed:?}");
    let rest = typed[0]
        .strip_prefix(&format!("<end:{sure} "))
        .unwrap_or_else(|| panic!("the sure words {sure:?} come first: {typed:?}"));
    assert!(
        rest.starts_with("word1"),
        "then the open phrase's guess: {typed:?}"
    );
    wait_for(
        &events,
        |e| matches!(e, Event::Error(m) if m.starts_with("engine:")),
    );
    if fault != Fault::Fails {
        // The next yap runs on a model built again.
        assert_eq!(state_of(handle.toggle()), State::Listening);
        wait_for(&events, |e| matches!(e, Event::Words(_)));
        assert_eq!(tap_to_end(&handle), State::Idle);
        assert_eq!(builds.load(Ordering::Relaxed), 2);
        assert_eq!(sink.0.lock().unwrap().len(), 2);
    }
}

#[test]
fn a_final_reading_that_cannot_be_made_types_the_words_the_preview_showed() {
    breaks_at_the_end(Fault::Fails);
    breaks_at_the_end(Fault::Dies);
    breaks_at_the_end(Fault::Hangs);
}

#[test]
fn listening_for_the_settings_window_shows_the_preview_and_types_and_clicks_nothing() {
    let (handle, events, sink, _) = start(&text(""), 1000);
    assert_eq!(events.recv().unwrap(), Event::State(State::Idle));
    handle.hear(true);
    let mut seen = Vec::new();
    wait_for(&events, |e| {
        seen.push(e.clone());
        matches!(e, Event::Words(_))
    });
    handle.hear(false);
    // The core answers in order, so once it has, listening has ended and its events are in.
    assert_eq!(state_of(handle.status()), State::Idle);
    seen.extend(events.try_iter());
    assert!(
        seen.iter().any(|e| matches!(e, Event::Level(_))),
        "{seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, Event::State(_) | Event::CaptureStarted)),
        "no state change and no listening click: {seen:?}"
    );
    assert!(sink.0.lock().unwrap().is_empty(), "nothing is typed");
}

#[test]
fn a_yap_ends_listening_and_listening_is_refused_during_a_yap_and_while_off() {
    let (handle, events, sink, _) = start(&text(""), 1000);
    assert_eq!(events.recv().unwrap(), Event::State(State::Idle));
    handle.hear(true);
    wait_for(&events, |e| matches!(e, Event::Level(_)));
    assert_eq!(state_of(handle.toggle()), State::Listening);
    handle.hear(true); // refused: the yap is the one capture
    wait_for(&events, |e| matches!(e, Event::Words(_)));
    assert_eq!(tap_to_end(&handle), State::Idle);
    let typed = sink.0.lock().unwrap().clone();
    assert_eq!(typed.len(), 1, "one yap, one text: {typed:?}");

    assert_eq!(state_of(handle.send(Command::Off)), State::Off);
    handle.hear(true);
    assert_eq!(state_of(handle.status()), State::Off);
    let _ = events.try_iter().count();
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        !events.try_iter().any(|e| matches!(e, Event::Level(_))),
        "the microphone stays closed while the app is off"
    );
}

#[test]
fn a_model_a_reload_changes_is_loaded_at_the_reload_not_at_the_next_tap() {
    let file: File = Arc::new(Mutex::new(text("")));
    let loaded = Arc::new(AtomicUsize::new(0));
    let (made, reader) = (loaded.clone(), file.clone());
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::from_toml(&text("")).unwrap(),
            load: Box::new(move || Config::from_toml(&reader.lock().unwrap())),
            build: Box::new(move |_| {
                // A model takes a while to load, and is loaded when the build returns.
                std::thread::sleep(Duration::from_millis(100));
                made.fetch_add(1, Ordering::Relaxed);
                Ok((Box::new(StubEngine), Box::new(StubCapture::default())))
            }),
            sink: Box::new(Collect::default()),
        },
        Bus::new(),
    )
    .unwrap();
    assert_eq!(loaded.load(Ordering::Relaxed), 1);
    *file.lock().unwrap() = "[engine]\nname = \"parakeet\"\n[sounds]\nclicks = false\n".into();
    assert!(matches!(handle.send(Command::Reload), Reply::Ok(_)));
    // The person's next tap opens the microphone at once: the load is already behind them.
    assert_eq!(loaded.load(Ordering::Relaxed), 2);
}

/// Reads speech as no words at all, the way Whisper does when it takes a segment for not speech.
struct Mute;

impl Engine for Mute {
    fn name(&self) -> &str {
        "mute"
    }
    fn read(&mut self, _: &[f32]) -> taptoyap::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn speech_that_reads_as_no_words_is_said_and_not_ended_as_done() {
    let chunks: Vec<Vec<f32>> = [room(300), voice(1500)].concat();
    let (handle, events, sink) = scripted(|_| Box::new(Mute), chunks, true);
    assert_eq!(state_of(handle.toggle()), State::Listening);
    wait_for(
        &events,
        |e| matches!(e, Event::Elapsed(d) if *d >= Duration::from_millis(1500)),
    );
    assert_eq!(tap_to_end(&handle), State::Idle);
    let Event::Error(msg) = wait_for(&events, |e| matches!(e, Event::Error(_))) else {
        unreachable!()
    };
    assert!(msg.contains("no words"), "{msg}");
    let said = "Could not make out what was said";
    assert_eq!(failed(&events), said);
    assert!(sink.0.lock().unwrap().is_empty());
}

#[test]
fn a_reload_answers_with_the_words_it_loaded_and_the_first_line_it_skipped() {
    let dir = std::env::temp_dir().join(format!("taptoyap-loop-reply-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.toml");
    let reader = path.clone();
    let (handle, _join) = core::spawn(
        Parts {
            config: Config::default(),
            load: Box::new(move || Config::load(&reader)),
            build: Box::new(|_| Ok((Box::new(StubEngine), Box::new(StubCapture::default())))),
            sink: Box::new(Collect::default()),
        },
        Bus::new(),
    )
    .unwrap();
    let Reply::Ok(status) = handle.status() else {
        panic!("status")
    };
    assert_eq!((status.words, status.skipped), (0, 0));
    std::fs::write(
        dir.join("words.jsonl"),
        "{\"term\":\"Smitner\"}\n{\"trem\":\"x\"}\n{\"term\":\"Glen\"}\n",
    )
    .unwrap();
    let Reply::Ok(status) = handle.send(Command::Reload) else {
        panic!("reload")
    };
    assert_eq!((status.words, status.skipped), (2, 1));
    let why = status.first_skip.unwrap();
    assert!(why.starts_with("line 2: unknown field"), "{why}");
    std::fs::remove_dir_all(&dir).unwrap();
}
