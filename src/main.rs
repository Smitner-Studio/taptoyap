//! `taptoyap run | open | toggle | status | on | off | reload | settings | tap down|up | listen | read | words`.
//! Exit codes: 0 done, 1 failed, 2 usage.

use std::io::{Read, Write};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{ExitCode, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use taptoyap::config::{self, Config};
use taptoyap::control::{self, Command, Reply};
use taptoyap::core::{self, Parts};
use taptoyap::event::{Bus, Event, State};
use taptoyap::phrase::Phrases;
use taptoyap::typing::{Sink, StdoutSink, TypingSink};
use taptoyap::ui::sounds;
use taptoyap::words;
use taptoyap::{Error, Result, capture, transcribe, trigger, ui};

const USAGE: &str = "usage: taptoyap run | open | toggle | status | on | off | reload | settings | tap down|up | listen | read | words | --version";

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    let result = match arg.as_deref() {
        Some("--version" | "-V") => {
            let version = env!("CARGO_PKG_VERSION");
            // Every build that leaves its checkout says which commit it is; a plain `cargo build` does not.
            match option_env!("TAPTOYAP_COMMIT") {
                Some(commit) if !commit.is_empty() => println!("taptoyap {version} ({commit})"),
                _ => println!("taptoyap {version}"),
            }
            Ok(())
        }
        Some("run") => run(),
        // How macOS starts the app: opened, with no verb.
        None if taptoyap::bundled() => run(),
        // It shows no window. As the app it would hear with the app's permission, for whichever
        // program started it.
        Some("listen") if taptoyap::signed_as_app() => Err(Error::new(
            "the Mac app does not listen unseen; use a yap, or `cargo run -- listen` in a terminal",
        )),
        Some("listen") => listen(),
        Some("read") if std::env::args().len() == 2 => read(),
        Some("open") => open(),
        Some("words") if std::env::args().len() == 2 => words(),
        Some(verb @ ("toggle" | "status" | "on" | "off" | "reload" | "settings")) => {
            // The verbs are Command's own names.
            let cmd = verb.parse::<Command>().expect("verb checked above");
            client(cmd)
        }
        // `tap down|up`, stamped with this process's start time (see `control::start_ms`).
        Some("tap") => {
            let args: Vec<String> = std::env::args().skip(2).collect();
            match args.as_slice() {
                [sub] if sub == "down" || sub == "up" => control::start_ms()
                    .and_then(|ms| format!("tap {sub} {ms}").parse::<Command>())
                    .and_then(client),
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("taptoyap: {e}");
            #[cfg(target_os = "macos")]
            if arg.is_none() {
                taptoyap::start_failed(&e);
            }
            // A launcher and a login have no terminal to read this in.
            #[cfg(target_os = "linux")]
            if matches!(arg.as_deref(), Some("run" | "open")) {
                taptoyap::start_failed(&e);
            }
            ExitCode::FAILURE
        }
    }
}

fn parts(config: Config, sink: Box<dyn Sink>) -> Result<Parts> {
    let path = config::path()?;
    Ok(Parts {
        config,
        load: Box::new(move || Config::load(&path)),
        build: Box::new(|cfg| Ok((transcribe::build(cfg)?, capture::default_capture(cfg)?))),
        sink,
    })
}

/// What a start cannot do without, asked first: on X11 no window and no word would ever come, and a processor without
/// AVX2 ends the program at the first call of a speech library that is built for it.
#[cfg(target_os = "linux")]
fn runs_here() -> Result<()> {
    let has = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if has("DISPLAY") && !has("WAYLAND_DISPLAY") {
        let why = "This desktop runs on X11, and Tap to Yap needs Wayland";
        return Err(Error::new(why));
    }
    #[cfg(target_arch = "x86_64")]
    if option_env!("TRANSCRIBE_CMAKE_ARGS").is_some_and(|args| args.contains("AVX2=ON"))
        && !std::arch::is_x86_feature_detected!("avx2")
    {
        let why = "This processor has no AVX2, which this build of Tap to Yap needs";
        return Err(Error::new(why));
    }
    Ok(())
}

/// The long-running instance: core, control socket, triggers, UI. It holds the instance lock for
/// its life and exits non-zero if the core thread ends.
fn run() -> Result<()> {
    #[cfg(target_os = "linux")]
    runs_here()?;
    let socket = control::socket_path()?;
    let _lock = control::lock(&socket)?;
    let bus = Bus::new();
    let cfg = Config::load(&config::path()?)?;
    let typing = TypingSink::start(bus.clone());
    let parts = parts(cfg.clone(), Box::new(typing.clone()))?;
    let listener = control::bind(&socket)?;
    // Problems go to stderr, which the journal keeps (events carry no dictated text).
    let problems = bus.subscribe();
    std::thread::spawn(move || {
        for event in problems {
            if let Event::Error(e) = event {
                eprintln!("taptoyap: {e}");
            }
        }
    });
    sounds::start(&bus, cfg.sounds.clicks);
    let (handle, core_thread) = core::spawn(parts, bus.clone())?;
    // A stop (systemd's, a logout, a newer instance) takes the same road as the tray's Quit.
    let (wake, inbox) = std::sync::mpsc::channel();
    let (quit, h) = (wake.clone(), handle.clone());
    #[cfg(target_os = "macos")]
    let typist = typing.clone();
    on_interrupt(move || {
        // Blocks until the yap that was running has handed its text over.
        h.send(Command::Off);
        // AppKit ends the process when the UI quits, so `ui::start` never returns to the wait
        // below: a quit there waits for the typist first.
        #[cfg(target_os = "macos")]
        typist.settle(control::QUIT_WAIT);
        let _ = quit.send(ui::Wake::Quit);
    })?;
    trigger::start(&cfg, &handle, &bus);
    #[cfg(target_os = "macos")]
    taptoyap::asleep::watch(&cfg, &bus);
    // Subscribed before the socket serves, so a reload through it cannot pass the UI by.
    let (tray_events, popup_events) = (bus.subscribe(), bus.subscribe());
    let server = handle.clone();
    std::thread::spawn(move || control::serve(listener, server));
    // The UI blocks the main thread until the app quits, so the core's death is watched here.
    std::thread::spawn(move || {
        let _ = core_thread.join();
        eprintln!("taptoyap: the core thread ended");
        std::process::exit(1);
    });
    // Returns only when the tray's Quit or a signal ends it. A yap that was ending has handed
    // its text over by then: the exit waits for it to be typed.
    ui::start(&cfg, &handle, wake, inbox, tray_events, popup_events);
    typing.settle(control::QUIT_WAIT);
    Ok(())
}

/// The write end of the pipe the signal handler pokes; the watcher reads the other end.
static SIGNAL_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_: i32) {
    let fd = SIGNAL_FD.load(Ordering::Relaxed);
    // SAFETY: write(2) of one byte from a static is async-signal-safe.
    unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
}

/// Run `first` on the first SIGINT, SIGTERM or SIGHUP; a second one exits at once. The handler
/// only writes a byte to a pipe and a thread blocks reading it, so a signal waits on nothing.
fn on_interrupt(first: impl FnOnce() + Send + 'static) -> Result<()> {
    let (mut pipe, poke) = std::io::pipe()?;
    let poke = poke.into_raw_fd();
    // SAFETY: fcntl and signal take no memory of ours.
    unsafe {
        // A full pipe must not block the handler.
        libc::fcntl(poke, libc::F_SETFL, libc::O_NONBLOCK);
        SIGNAL_FD.store(poke, Ordering::Relaxed);
        let handler = on_signal as extern "C" fn(i32) as libc::sighandler_t;
        for sig in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::signal(sig, handler);
        }
    }
    std::thread::spawn(move || {
        let (mut first, mut byte) = (Some(first), [0u8]);
        while pipe.read_exact(&mut byte).is_ok() {
            match first.take() {
                // Its own thread: it may block while the second signal is read.
                Some(f) => drop(std::thread::spawn(f)),
                None => std::process::exit(130),
            }
        }
    });
    Ok(())
}

/// One yap with no running instance: words to stdout, ends on quiet, SIGINT or SIGTERM.
fn listen() -> Result<()> {
    let parts = parts(Config::load(&config::path()?)?, Box::new(StdoutSink))?;
    let bus = Bus::new();
    let events = bus.subscribe();
    sounds::start(&bus, parts.config.sounds.clicks);
    let (handle, _core) = core::spawn(parts, bus)?;
    if let Reply::Err(e) = handle.toggle() {
        return Err(Error::new(e));
    }
    // The first signal ends the yap (and stays off), so what was said is read and printed before
    // the process exits. Stdin is never read: a bind or script has none.
    let h = handle.clone();
    on_interrupt(move || h.post(Command::Off))?;
    let (mut failures, mut listening, mut finished) = (Vec::new(), false, false);
    for event in events {
        match event {
            Event::Error(e) => failures.push(e),
            Event::State(State::Listening) => listening = true,
            Event::State(State::Idle | State::Off) if listening => {
                finished = true;
                break;
            }
            _ => {}
        }
    }
    // Main reports the failure once, each problem on its own line.
    if !failures.is_empty() {
        return Err(Error::new(failures.join("\ntaptoyap: ")));
    }
    if finished {
        Ok(())
    } else {
        Err(Error::new("the core thread ended"))
    }
}

/// `taptoyap read`: a recording on stdin, its words on stdout, by the judge, the engine and the rule for names
/// that a yap has. No speech in it is no output. It needs no running app and opens no microphone and no window,
/// so the Mac app has nothing to lend it.
fn read() -> Result<()> {
    let mut clip = Vec::new();
    std::io::stdin().read_to_end(&mut clip)?;
    let sound = capture::parse_wav(&clip).map_err(|e| Error::new(format!("stdin: {e}")))?;
    let cfg = Config::load(&config::path()?)?;
    let engine = transcribe::build(&cfg)?;
    let mut phrases = Phrases::default();
    phrases.push(&sound, false);
    let reading = transcribe::Transcriber::new(engine).finish(sound, phrases.ended());
    if !reading.text.is_empty() {
        StdoutSink.end(&words::Spelling::new(cfg.fixed()).text(&reading.text));
    }
    match reading.problem {
        Some(p) => Err(Error::new(format!("engine: {p}"))),
        None => Ok(()),
    }
}

/// `taptoyap words`: where the words file is, how many words it holds and who reads them, the lines
/// skipped, and how to teach it. Needs no running app, and no valid config: a config that will
/// not load is said, and the words are still reported with the defaults beside them.
fn words() -> Result<()> {
    let path = config::path()?;
    let cfg = config::Config::load(&path).unwrap_or_else(|e| {
        eprintln!("taptoyap: {e}; the settings below are the defaults");
        let (words, words_skipped) = words::load(&words::path_beside(&path), false);
        config::Config {
            words,
            words_skipped,
            ..Default::default()
        }
    });
    print!("{}", words::report(&words::path_beside(&path), &cfg));
    Ok(())
}

/// The journal as the log of a program that is started here, opened the way `sd_journal_stream_fd` does it.
/// `None` where there is no journal. What GNOME starts at login has the same one.
fn journal() -> Option<Stdio> {
    let mut log = UnixStream::connect("/run/systemd/journal/stdout").ok()?;
    // Its name, no unit, every line at level 6 (info), and no copy to syslog, the kernel or a console.
    log.write_all(b"taptoyap\n\n6\n0\n0\n0\n0\n").ok()?;
    Some(OwnedFd::from(log).into())
}

/// The launcher's verb (the desktop file's Exec): show the settings of a running instance, else
/// start Tap to Yap the way a login does (the user service, when there is one) or on its own,
/// detached from the launcher.
fn open() -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::Command as Proc;
    const UNIT: &str = "taptoyap.service";
    let has_service = cfg!(target_os = "linux")
        && Proc::new("systemctl")
            .args(["--user", "cat", UNIT])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
    let how = control::open(&control::socket_path()?, has_service, |how| match how {
        control::Opened::Service => {
            let status = Proc::new("systemctl")
                .args(["--user", "start", UNIT])
                .status()?;
            status
                .success()
                .then_some(())
                .ok_or_else(|| Error::new(format!("systemctl --user start {UNIT} failed")))
        }
        _ => {
            #[cfg(target_os = "linux")]
            runs_here()?;
            // Through its link the Mac app is no app to macOS, which finds neither its models nor its permissions.
            let program = std::env::current_exe()?.canonicalize()?;
            let app = program.ancestors().nth(3);
            if let Some(app) = app.filter(|a| a.extension().is_some_and(|e| e == "app")) {
                let status = Proc::new("/usr/bin/open").arg(app).status()?;
                let failed = || Error::new(format!("macOS did not open {}", app.display()));
                return status.success().then_some(()).ok_or_else(failed);
            }
            Proc::new(std::env::current_exe()?)
                .arg("run")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(journal().unwrap_or_else(Stdio::null))
                .process_group(0)
                .spawn()?;
            Ok(())
        }
    })?;
    eprintln!(
        "taptoyap: {}",
        match how {
            control::Opened::Settings => "asked the running instance for its settings",
            control::Opened::Service => "started the user service",
            control::Opened::Run => "started Tap to Yap",
        }
    );
    // On a Mac the app's own welcome tells it.
    #[cfg(target_os = "linux")]
    if how != control::Opened::Settings {
        let key = match taptoyap::wl::desktop() {
            Some(_) => "press the key you gave `taptoyap toggle`",
            None => "press the key you gave `taptoyap toggle`, double-tap Super if you bound that,",
        };
        eprintln!("Click where you want to write, {key} or tap your earbud, and talk.");
    }
    Ok(())
}

fn client(cmd: Command) -> Result<()> {
    let path = control::socket_path()?;
    if cmd.is_bind() {
        // A bind runs `tap` on every Super, app or no app: it sends and goes, and no app is not
        // worth a message.
        return control::send(&path, cmd);
    }
    match control::request(&path, cmd)? {
        Some(reply) => println!("{reply}"),
        None => {
            let why = format!(
                "taptoyap is not running (nothing listens at {})",
                path.display()
            );
            let start = "Start it from your programs, or with `taptoyap open`";
            let error = Error::new(why).say(start);
            // A key has no terminal to read this in. What a running app could not do, it has told itself.
            #[cfg(target_os = "linux")]
            if cmd == Command::Toggle {
                taptoyap::start_failed(&error);
            }
            return Err(error);
        }
    }
    Ok(())
}
