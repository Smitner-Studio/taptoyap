//! The control protocol: `taptoyap toggle|status|on|off|reload|settings|tap down|tap up` against the
//! running instance, over a Unix socket at `$XDG_RUNTIME_DIR/taptoyap.sock`.
//!
//! One line each way, then the connection closes. Request: `toggle`, `status`, `on`, `off`, `reload`, `settings`,
//! `tap down <ms>` or `tap up <ms>`; `taptoyap tap down|up` adds the stamp itself.
//! Reply: `ok state=<state> elapsed_ms=<n> engine=<name> words=<n> skipped=<n>`, then
//! ` names=on` while the wrong spellings under `said` are replaced (`typing.fix_names`), then
//! ` earbud=on` while the earbud tap is on (macOS), then ` first_skip=<line N: why>` when a line of the words file was skipped (it runs to the end of the
//! line), or `err <message>`; a script splits on spaces and `=`. `toggle` while off is not an error: it is ignored and the reply says
//! `state=off`. One in the first 0.3 s of a yap does not end it (`core::GESTURE`), and the reply says `state=listening`. Clients are short-lived `taptoyap <verb>` runs, compositor binds and scripts.

use crate::core::Handle;
use crate::event::State;
use crate::transcribe::LONGEST_READ;
use crate::{Error, Result};
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Toggle,
    Status,
    On,
    Off,
    Reload,
    /// Show the settings panel; one already open stays open (`taptoyap open`).
    Settings,
    /// The tray's Settings item: show the panel, or close it when it is open.
    SettingsToggle,
    /// Left Super went down or up, stamped in ms since boot by the client process's start time:
    /// the core applies the double-tap rule (`trigger::tap`).
    TapDown(u64),
    TapUp(u64),
    /// An earbud's tap: `Toggle`, but the log can name it. Said inside the process only.
    Earbud,
    /// Another key or a click took part in the taps so far, so they are no double-tap (`macos/trigger.rs`).
    /// Said inside the process only: the socket does not take it.
    TapCancel,
}

impl Command {
    /// Sent by a compositor bind on every key event, app running or not.
    pub fn is_bind(&self) -> bool {
        matches!(self, Command::TapDown(_) | Command::TapUp(_))
    }
}

impl std::fmt::Display for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Command::Toggle => f.write_str("toggle"),
            Command::Status => f.write_str("status"),
            Command::On => f.write_str("on"),
            Command::Off => f.write_str("off"),
            Command::Reload => f.write_str("reload"),
            Command::Settings => f.write_str("settings"),
            Command::SettingsToggle => f.write_str("settings toggle"),
            Command::TapDown(ms) => write!(f, "tap down {ms}"),
            Command::TapUp(ms) => write!(f, "tap up {ms}"),
            Command::TapCancel => f.write_str("tap cancel"),
            Command::Earbud => f.write_str("earbud"),
        }
    }
}

/// When this process was created, in ms since boot: `/proc/self/stat`'s `starttime` (field 22), in
/// USER_HZ ticks (100 a second). A compositor forks a bind's command while it handles the key and
/// `sh -c` execs in place, so this is the key's time however late the process gets to run or to
/// reach the socket.
#[cfg(target_os = "linux")]
pub fn start_ms() -> Result<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat")?;
    // Fields count from the ')' that ends comm, which may hold spaces: the first after it is field 3.
    let after = stat.rsplit_once(')').map_or("", |(_, rest)| rest);
    let ticks: u64 = after
        .split_whitespace()
        .nth(19)
        .and_then(|f| f.parse().ok())
        .ok_or_else(|| Error::new("cannot read this process's start time"))?;
    Ok(ticks * 10)
}

#[cfg(target_os = "macos")]
pub fn start_ms() -> Result<u64> {
    Err(Error::new(
        "tap down and tap up are for a Linux compositor's binds; on macOS the app watches Command itself",
    ))
}

impl FromStr for Command {
    type Err = Error;
    fn from_str(line: &str) -> Result<Command> {
        let line = line.trim();
        for (verb, make) in [
            ("tap down ", Command::TapDown as fn(u64) -> Command),
            ("tap up ", Command::TapUp),
        ] {
            if let Some(ms) = line.strip_prefix(verb) {
                let ms = ms
                    .parse()
                    .map_err(|_| Error::new(format!("bad stamp {ms:?}")))?;
                return Ok(make(ms));
            }
        }
        match line {
            "toggle" => Ok(Command::Toggle),
            "status" => Ok(Command::Status),
            "on" => Ok(Command::On),
            "off" => Ok(Command::Off),
            "reload" => Ok(Command::Reload),
            "settings" => Ok(Command::Settings),
            "settings toggle" => Ok(Command::SettingsToggle),
            other => Err(Error::new(format!("unknown command {other:?}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub elapsed: Duration,
    pub engine: String,
    /// The words loaded from the words file, the lines it skipped and the first reason, as of the
    /// last load: what `taptoyap reload` answers with, so an agent that edited the file can check.
    pub words: usize,
    pub skipped: usize,
    pub first_skip: Option<String>,
    /// Whether the wrong spellings under `said` are replaced (`typing.fix_names`).
    pub names: bool,
    /// macOS: the earbud tap is switched on and the app is not Off. The player that has the earbud's
    /// tap can ask, and pass a tap on with `toggle`.
    pub earbud: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ok(Status),
    Err(String),
}

impl std::fmt::Display for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reply::Ok(s) => {
                write!(
                    f,
                    "ok state={} elapsed_ms={} engine={} words={} skipped={}",
                    s.state,
                    s.elapsed.as_millis(),
                    s.engine,
                    s.words,
                    s.skipped
                )?;
                if s.names {
                    f.write_str(" names=on")?;
                }
                if s.earbud {
                    f.write_str(" earbud=on")?;
                }
                match &s.first_skip {
                    Some(why) => write!(f, " first_skip={}", why.replace(['\n', '\r'], " ")),
                    None => Ok(()),
                }
            }
            Reply::Err(m) => write!(f, "err {}", m.replace(['\n', '\r'], " ")),
        }
    }
}

/// `$XDG_RUNTIME_DIR/taptoyap.sock`. No fallback to a shared directory such as /tmp.
pub fn socket_path_from(xdg_runtime_dir: Option<OsString>) -> Result<PathBuf> {
    match xdg_runtime_dir {
        Some(d) if !d.is_empty() => Ok(PathBuf::from(d).join("taptoyap.sock")),
        _ => Err(Error::new("XDG_RUNTIME_DIR is not set")),
    }
}

pub fn socket_path() -> Result<PathBuf> {
    socket_path_from(runtime_dir())
}

/// The directory the socket, the lock and the clicks live in, private to the person:
/// `$XDG_RUNTIME_DIR`, which macOS does not set, so there it is else the system's own per-user
/// temporary directory.
pub fn runtime_dir() -> Option<OsString> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR");
    #[cfg(target_os = "macos")]
    let dir = dir.or_else(user_temp_dir);
    dir
}

/// Asked of the system and not read from `TMPDIR`: a shell can change that, and a client must find
/// the instance from any shell.
#[cfg(target_os = "macos")]
fn user_temp_dir() -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    let mut buf = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: confstr writes at most `buf.len()` bytes into `buf`.
    let n = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    // `n` counts the NUL; 0 is an error, more than the buffer a path cut short.
    if n == 0 || n > buf.len() {
        return None;
    }
    buf.truncate(n - 1);
    Some(OsString::from_vec(buf))
}

/// The longest a stop (Quit, a signal) waits for the last text to land: a text waiting for a
/// window that never comes goes to the clipboard after ten seconds. A takeover's TERM grace
/// (`lock`) counts this in, so it never kills a hand-over that is still allowed to finish.
pub const QUIT_WAIT: Duration = Duration::from_secs(15);

/// How long the core can be busy with a yap that ended because of one read that hangs: until that is given up,
/// and then the tidy-up of the words the pop-up showed (`endpoint.timeout_secs`, 10 s unless set). A shorter yap's is
/// given up sooner. Every wait for the core is this and what else comes before the answer, with 5 s to spare:
/// `REPLY_WITHIN` for a client, `TERM_GRACE` for a newer instance, which also waits for the typist. The last is written out
/// where no code can take it from here: `share/macos/open.sh` and `TimeoutStopSec` in `nix/hm-module.nix`.
const BUSY: Duration = LONGEST_READ.saturating_add(Duration::from_secs(10));
const SPARE: Duration = Duration::from_secs(5);
/// How long a client waits for the instance's reply. A core stuck for good must not hold every
/// script's process for ever.
const REPLY_WITHIN: Duration = BUSY.saturating_add(SPARE);
/// How long a newer instance leaves the one before it to quit.
const TERM_GRACE: Duration = BUSY.saturating_add(QUIT_WAIT).saturating_add(SPARE);

/// Take the instance lock, `taptoyap.lock` beside the socket, for the life of the returned file.
/// The newest instance wins: a holder in another process (a stray of any version, with or without
/// a tray) gets TERM and, after `TERM_GRACE`, KILL, then this takes the lock, so an old instance never
/// blocks a start. The holder's pid is the one the kernel lists for the flock in `/proc/locks`;
/// macOS has no such list, so there a second instance is refused and the first one stays.
pub fn lock(socket: &Path) -> Result<File> {
    let file = File::create(socket.with_extension("lock"))?;
    if try_take(&file)? {
        return Ok(file);
    }
    let Some(pid) = holder(&file) else {
        return Err(Error::new("taptoyap is already running"));
    };
    eprintln!("taptoyap: replacing the instance already running (pid {pid})");
    let graces = [
        (libc::SIGTERM, TERM_GRACE),
        (libc::SIGKILL, Duration::from_secs(2)),
    ];
    for (signal, wait) in graces {
        // SAFETY: kill(2) with a pid and a signal number reads no memory.
        unsafe { libc::kill(pid, signal) };
        for _ in 0..wait.as_millis() / 50 {
            if try_take(&file)? {
                return Ok(file);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Err(Error::new(format!(
        "taptoyap is already running (pid {pid} did not end)"
    )))
}

fn try_take(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// The other process holding this file's flock, from `/proc/locks`.
#[cfg(target_os = "linux")]
fn holder(file: &File) -> Option<i32> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata().ok()?;
    let locks = std::fs::read_to_string("/proc/locks").ok()?;
    holder_in(&locks, meta.dev(), meta.ino(), std::process::id())
}

#[cfg(target_os = "macos")]
fn holder(_: &File) -> Option<i32> {
    None
}

/// The pid on the `FLOCK` line of `locks` for the file `ino` on device `dev`, other than `own`.
/// A line reads `1: FLOCK ADVISORY WRITE <pid> <major>:<minor>:<inode> 0 EOF`, major and minor in
/// hex, the inode in decimal; an inode number alone repeats across filesystems.
#[cfg(target_os = "linux")]
fn holder_in(locks: &str, dev: u64, ino: u64, own: u32) -> Option<i32> {
    let (major, minor) = (libc::major(dev) as u64, libc::minor(dev) as u64);
    locks.lines().find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        let mut id = f.get(5)?.split(':');
        let on_file = u64::from_str_radix(id.next()?, 16) == Ok(major)
            && u64::from_str_radix(id.next()?, 16) == Ok(minor)
            && id.next()?.parse::<u64>() == Ok(ino);
        let pid = f.get(4)?.parse::<i32>().ok()?;
        (f.get(1) == Some(&"FLOCK") && on_file && pid > 1 && pid as u32 != own).then_some(pid)
    })
}

/// Bind the socket. The caller holds the lock, so a file already there is stale and replaced.
pub fn bind(path: &Path) -> Result<UnixListener> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(UnixListener::bind(path)?)
}

/// Answer clients until the process ends. One thread per connection, each bounded by a timeout.
pub fn serve(listener: UnixListener, handle: Handle) {
    for conn in listener.incoming().flatten() {
        let handle = handle.clone();
        std::thread::spawn(move || {
            let _ = answer(conn, &handle);
        });
    }
}

fn answer(conn: UnixStream, handle: &Handle) -> Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&conn).take(256).read_line(&mut line)?;
    let reply = match line.parse::<Command>() {
        Ok(cmd) => handle.send(cmd),
        Err(e) => Reply::Err(e.to_string()),
    };
    // In one write: `writeln!` sends its pieces, and a client may take the first for the whole line.
    (&conn).write_all(format!("{reply}\n").as_bytes())?;
    Ok(())
}

/// The connection to the instance listening at `path`; `None` when none does: no socket, or a
/// stale file nobody listens on.
fn connect(path: &Path) -> Result<Option<UnixStream>> {
    match UnixStream::connect(path) {
        Ok(conn) => Ok(Some(conn)),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            Ok(None)
        }
        Err(e) => Err(Error::new(format!(
            "cannot connect to {}: {e}",
            path.display()
        ))),
    }
}

/// Send one command to the instance listening at `path`: its reply line, or the message of an
/// `err` reply as the error. `None` when no instance listens there.
pub fn request(path: &Path, cmd: Command) -> Result<Option<String>> {
    request_within(path, cmd, REPLY_WITHIN)
}

fn request_within(path: &Path, cmd: Command, within: Duration) -> Result<Option<String>> {
    let Some(mut conn) = connect(path)? else {
        return Ok(None);
    };
    conn.set_read_timeout(Some(within))?;
    let mut line = String::new();
    let asked = writeln!(conn, "{cmd}");
    match asked.and_then(|()| BufReader::new(conn).read_line(&mut line)) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(e) if gone(&e) => return Ok(None),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            return Err(Error::new(format!(
                "taptoyap did not answer within {} s",
                within.as_secs_f32()
            )));
        }
        Err(e) => return Err(e.into()),
    }
    let line = line.trim();
    match line.strip_prefix("err ") {
        Some(msg) => Err(Error::new(msg)),
        None if line.starts_with("ok ") => Ok(Some(line.to_string())),
        None => Err(Error::new(format!("bad reply {line:?}"))),
    }
}

/// The instance left with the question unanswered, as one that quits does: there is none any more.
fn gone(e: &std::io::Error) -> bool {
    use ErrorKind::{BrokenPipe, ConnectionReset};
    matches!(e.kind(), BrokenPipe | ConnectionReset)
}

/// How `taptoyap open` got Tap to Yap in front of the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opened {
    /// An instance was running: it was asked to show its settings.
    Settings,
    /// Not running, and the user service exists: the service was started.
    Service,
    /// Not running and no service: `taptoyap run` was started on its own.
    Run,
}

/// The launcher's verb. A running instance at `socket` is asked for its settings window; with
/// none, `start` is given how to start one: the user service when `has_service`, else `run`.
pub fn open(
    socket: &Path,
    has_service: bool,
    start: impl FnOnce(Opened) -> Result<()>,
) -> Result<Opened> {
    if request(socket, Command::Settings)?.is_some() {
        return Ok(Opened::Settings);
    }
    let how = if has_service {
        Opened::Service
    } else {
        Opened::Run
    };
    start(how)?;
    Ok(how)
}

/// Send one command and leave without waiting for the reply: for a bind, which prints nothing and
/// so need not outlive the core's work on the command (a yap's final reading can take seconds).
/// The instance finds the connection closed when it writes its reply and drops it. Does nothing
/// when no instance listens at `path`.
pub fn send(path: &Path, cmd: Command) -> Result<()> {
    let Some(mut conn) = connect(path)? else {
        return Ok(());
    };
    match writeln!(conn, "{cmd}") {
        Err(e) if !gone(&e) => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A socket path no instance listens on, or one a stub instance answers `ok` on.
    fn socket(name: &str, serve: bool) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("taptoyap-{name}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        if serve {
            let listener = UnixListener::bind(&path).unwrap();
            std::thread::spawn(move || {
                for conn in listener.incoming().flatten() {
                    let mut line = String::new();
                    BufReader::new(&conn).read_line(&mut line).unwrap();
                    writeln!(&conn, "ok state=idle elapsed_ms=0 engine=stub").unwrap();
                    assert_eq!(line.trim(), "settings");
                }
            });
        }
        path
    }

    #[test]
    fn open_asks_a_running_instance_and_starts_none_else() {
        let running = socket("open-running", true);
        let opened = open(&running, true, |_| panic!("a second instance was started"));
        assert_eq!(opened.unwrap(), Opened::Settings);
        let _ = std::fs::remove_file(&running);
    }

    #[test]
    fn open_starts_the_service_when_it_exists_and_run_when_it_does_not() {
        let nowhere = socket("open-none", false);
        for (has_service, want) in [(true, Opened::Service), (false, Opened::Run)] {
            let mut started = None;
            let opened = open(&nowhere, has_service, |how| {
                started = Some(how);
                Ok(())
            });
            assert_eq!(opened.unwrap(), want);
            assert_eq!(started, Some(want));
        }
        // A start that fails is the launcher's failure.
        assert!(open(&nowhere, false, |_| Err(Error::new("no"))).is_err());
    }

    #[test]
    fn commands_parse_exactly() {
        assert_eq!("toggle\n".parse::<Command>().unwrap(), Command::Toggle);
        assert_eq!(" status ".parse::<Command>().unwrap(), Command::Status);
        assert_eq!("on".parse::<Command>().unwrap(), Command::On);
        assert_eq!("off".parse::<Command>().unwrap(), Command::Off);
        assert_eq!("reload".parse::<Command>().unwrap(), Command::Reload);
        assert_eq!("settings".parse::<Command>().unwrap(), Command::Settings);
        assert_eq!(
            "settings toggle".parse::<Command>().unwrap(),
            Command::SettingsToggle
        );
        assert_eq!(
            "tap down 123\n".parse::<Command>().unwrap(),
            Command::TapDown(123)
        );
        assert_eq!("tap up 7".parse::<Command>().unwrap(), Command::TapUp(7));
        assert_eq!(Command::TapUp(7).to_string(), "tap up 7");
        for bad in [
            "",
            "Toggle",
            "hold",
            "toggle now",
            "start",
            "tap",
            "tap left 1",
            "tap down",
            "tap down junk",
            "tap up -1",
            "tap cancel",
        ] {
            assert!(bad.parse::<Command>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn replies_are_one_line_in_the_documented_shape() {
        let mut status = Status {
            state: State::Listening,
            elapsed: Duration::from_millis(1234),
            engine: "stub".into(),
            words: 3,
            skipped: 0,
            first_skip: None,
            names: false,
            earbud: false,
        };
        assert_eq!(
            Reply::Ok(status.clone()).to_string(),
            "ok state=listening elapsed_ms=1234 engine=stub words=3 skipped=0"
        );
        status.earbud = true;
        assert_eq!(
            Reply::Ok(status.clone()).to_string(),
            "ok state=listening elapsed_ms=1234 engine=stub words=3 skipped=0 earbud=on"
        );
        status.earbud = false;
        status.names = true;
        status.skipped = 2;
        status.first_skip = Some("line 4: unknown field \"trem\"".into());
        assert_eq!(
            Reply::Ok(status).to_string(),
            "ok state=listening elapsed_ms=1234 engine=stub words=3 skipped=2 names=on \
             first_skip=line 4: unknown field \"trem\""
        );
        assert_eq!(Reply::Err("a\nb".into()).to_string(), "err a b");
    }

    #[test]
    fn only_a_bind_stays_silent_when_no_instance_runs() {
        // main.rs exits 0 without a word for these (a bind fires on every key, app or not) and
        // 1 with the message for the rest.
        for (cmd, bind) in [
            (Command::TapDown(1), true),
            (Command::TapUp(1), true),
            (Command::Toggle, false),
            (Command::Status, false),
            (Command::On, false),
            (Command::Off, false),
            (Command::Reload, false),
            (Command::Settings, false),
            (Command::SettingsToggle, false),
        ] {
            assert_eq!(cmd.is_bind(), bind, "{cmd}");
        }
        let nowhere =
            std::env::temp_dir().join(format!("taptoyap-none-{}.sock", std::process::id()));
        assert_eq!(request(&nowhere, Command::Toggle).unwrap(), None);
    }

    #[test]
    fn an_instance_that_never_answers_ends_the_request_with_an_error() {
        let path = std::env::temp_dir().join(format!("taptoyap-mute-{}.sock", std::process::id()));
        let listener = bind(&path).unwrap();
        // Takes the connection and holds it open, as a core stuck for good would.
        let held = std::thread::spawn(move || listener.accept().map(|(conn, _)| conn));
        let started = std::time::Instant::now();
        let err = request_within(&path, Command::Toggle, Duration::from_millis(200)).unwrap_err();
        assert!(err.to_string().contains("did not answer"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "waited too long"
        );
        drop(held.join().unwrap());
        let _ = std::fs::remove_file(&path);
    }

    /// One that quits while it is asked. Another test that starts a program can hold a dropped listener open for a
    /// moment, so the test after this one meets the same.
    #[test]
    fn an_instance_that_leaves_without_an_answer_is_none() {
        let path = std::env::temp_dir().join(format!("taptoyap-left-{}.sock", std::process::id()));
        let listener = bind(&path).unwrap();
        let leaves = std::thread::spawn(move || {
            for _ in 0..2 {
                drop(listener.accept().unwrap());
            }
        });
        assert_eq!(request(&path, Command::Toggle).unwrap(), None);
        send(&path, Command::TapDown(1)).unwrap();
        leaves.join().unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_socket_file_nobody_listens_on_is_no_instance_too() {
        let stale =
            std::env::temp_dir().join(format!("taptoyap-stale-{}.sock", std::process::id()));
        drop(bind(&stale).unwrap());
        assert!(stale.exists());
        assert_eq!(request(&stale, Command::Status).unwrap(), None);
        let _ = std::fs::remove_file(&stale);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_lock_holder_is_the_flock_on_this_file_of_another_process() {
        // A tmpfs, device 0:23; the file's inode is 4242.
        let dev = libc::makedev(0, 23);
        let (major, minor) = (libc::major(dev), libc::minor(dev));
        let at = |kind: &str, pid: u32, maj: u32, min: u32, ino: u64| {
            format!("1: {kind} ADVISORY WRITE {pid} {maj:02x}:{min:02x}:{ino} 0 EOF\n")
        };
        let ours = at("FLOCK", 900, major, minor, 4242);
        let find = |text: &str| holder_in(text, dev, 4242, 100);
        assert_eq!(find(&ours), Some(900));
        // The same inode on another device, a POSIX lock, another inode, and our own pid.
        assert_eq!(find(&at("FLOCK", 900, major, minor + 1, 4242)), None);
        assert_eq!(find(&at("POSIX", 900, major, minor, 4242)), None);
        assert_eq!(find(&at("FLOCK", 900, major, minor, 4243)), None);
        assert_eq!(find(&at("FLOCK", 100, major, minor, 4242)), None);
        // Found among lines of other files, a waiter included.
        let mixed = format!(
            "{}2: -> FLOCK ADVISORY WRITE 7 {major:02x}:{minor:02x}:4242 0 EOF\n{ours}",
            at("FLOCK", 5, major, minor, 1)
        );
        assert_eq!(find(&mixed), Some(900));
    }

    #[test]
    fn whoever_waits_for_the_core_waits_longer_than_a_read_that_hangs() {
        let tidy = crate::config::Config::default().endpoint.timeout_secs;
        let busy = LONGEST_READ + Duration::from_secs(tidy.into());
        assert!(REPLY_WITHIN > busy, "a client");
        assert!(TERM_GRACE > busy + QUIT_WAIT, "a newer instance");
    }

    #[test]
    fn socket_path_needs_a_runtime_dir() {
        let p = socket_path_from(Some("/run/user/1".into())).unwrap();
        assert_eq!(p, PathBuf::from("/run/user/1/taptoyap.sock"));
        assert!(socket_path_from(None).is_err());
        assert!(socket_path_from(Some("".into())).is_err());
    }
}
