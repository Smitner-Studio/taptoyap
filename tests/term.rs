//! `taptoyap run` told to stop mid-yap: the words are typed and stay on the clipboard (no old
//! clipboard is put back) before it exits 0. The binary runs headless on the stub engine, with stand-ins for the clipboard and
//! the virtual keyboard first on its PATH. On macOS a bare binary presses no paste key, so the words
//! reach the clipboard alone, which is a pasteboard of the test's own.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use taptoyap::control::{self, Command as Ctl};

const CEILING: Duration = Duration::from_secs(30);

/// A stand-in for one of the desk's commands: `body` is its shell script.
fn tool(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn wait_exit(child: &mut Child) -> std::process::ExitStatus {
    let end = Instant::now() + CEILING;
    while Instant::now() < end {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    panic!("taptoyap run did not exit");
}

#[test]
fn a_term_mid_yap_types_the_words_leaves_them_on_the_clipboard_and_exits_zero() {
    let root = std::env::var_os("TMPDIR").map_or_else(std::env::temp_dir, Into::into);
    let dir = root.join(format!("taptoyap-term-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let (tools, run, cfg) = (dir.join("tools"), dir.join("run"), dir.join("cfg"));
    for d in [&tools, &run, &cfg.join("taptoyap")] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(
        cfg.join("taptoyap/config.toml"),
        "[engine]\nname = \"stub\"\n[audio]\nquiet_end = \"off\"\n[sounds]\nclicks = false\n",
    )
    .unwrap();
    // The clipboard is a file; every command is logged in order.
    let log = dir.join("log");
    let clip = dir.join("clip");
    let (log_s, clip_s) = (log.display(), clip.display());
    tool(
        &tools,
        "wl-copy",
        &format!(
            "case \"$1\" in --clear) rm -f {clip_s}; echo clear >> {log_s};; \
             *) cat > {clip_s}; echo \"set:$(cat {clip_s})\" >> {log_s};; esac"
        ),
    );
    tool(&tools, "wtype", &format!("echo paste >> {log_s}"));
    let path = format!(
        "{}:{}",
        tools.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let board = format!("taptoyap-term-{}", std::process::id());
    #[cfg(target_os = "macos")]
    own_board(&board);
    let mut child = Command::new(env!("CARGO_BIN_EXE_taptoyap"))
        .arg("run")
        .env("PATH", path)
        .env("TAPTOYAP_PASTEBOARD", &board)
        .env("XDG_RUNTIME_DIR", &run)
        .env("XDG_CONFIG_HOME", &cfg)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
        .env_remove("SWAYSOCK")
        .env_remove("TAPTOYAP_WAV")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();

    let socket = run.join("taptoyap.sock");
    // None while no instance answers yet.
    let ask = |c| control::request(&socket, c).ok().flatten();
    let end = Instant::now() + CEILING;
    while ask(Ctl::Status).is_none() {
        assert!(Instant::now() < end, "the instance never answered");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(ask(Ctl::Toggle).unwrap().contains("state=listening"));
    // Some audio has been heard: the yap has words to lose.
    while !ask(Ctl::Status)
        .unwrap()
        .split("elapsed_ms=")
        .nth(1)
        .is_some_and(|s| s.split(' ').next().and_then(|n| n.parse::<u64>().ok()) >= Some(500))
    {
        assert!(Instant::now() < end, "the yap never heard audio");
        std::thread::sleep(Duration::from_millis(50));
    }

    // SAFETY: kill(2) with our child's pid and a signal number reads no memory.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let status = wait_exit(&mut child);
    assert!(status.success(), "{status}");

    #[cfg(target_os = "macos")]
    {
        let words = take(&board);
        assert!(words.starts_with("word1 word2"), "{words:?}");
        assert!(!log.exists(), "no helper of the PATH's ran");
        let _ = fs::remove_dir_all(&dir);
    }
    #[cfg(target_os = "linux")]
    judge(&dir, &log);
}

/// Stop unless the pasteboard `name` is there, empty, and not the person's clipboard: nothing may be
/// started that could write to that.
#[cfg(target_os = "macos")]
fn own_board(name: &str) {
    use objc2_app_kit::NSPasteboard;
    let board = NSPasteboard::pasteboardWithName(&objc2_foundation::NSString::from_str(name));
    let general = NSPasteboard::generalPasteboard();
    assert_eq!(board.name().to_string(), name, "no pasteboard of its own");
    assert_ne!(board.name(), general.name(), "that is the clipboard");
    assert!(board.types().is_none_or(|t| t.is_empty()), "a used one");
}

/// The words on the pasteboard `name`, which is then given back to the system.
#[cfg(target_os = "macos")]
fn take(name: &str) -> String {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    let board = NSPasteboard::pasteboardWithName(&objc2_foundation::NSString::from_str(name));
    // SAFETY: a constant of the framework.
    let words = board.stringForType(unsafe { NSPasteboardTypeString });
    // SAFETY: the board is the test's own and used no more.
    let () = unsafe { objc2::msg_send![&*board, releaseGlobally] };
    words.map(|w| w.to_string()).unwrap_or_default()
}

/// The words were copied, then pasted, and nothing was put back.
#[cfg(target_os = "linux")]
fn judge(dir: &Path, log: &Path) {
    let log = fs::read_to_string(log).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert!(lines[0].starts_with("set:word1 word2"), "{lines:?}");
    assert!(lines.contains(&"paste"), "{lines:?}");
    assert!(
        !lines.contains(&"clear"),
        "no old clipboard is put back: {lines:?}"
    );
    assert_eq!(lines.last(), Some(&"paste"), "{lines:?}");
    let _ = fs::remove_dir_all(dir);
}
