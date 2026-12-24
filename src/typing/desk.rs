//! The real desk: Hyprland, Sway, niri or KWin for the focused window, `wl-copy` for the clipboard when this
//! process cannot serve it, `wtype` for the paste key (Wayland's virtual-keyboard protocol) or, where
//! the compositor has none, the remote-input portal (`portal`). The commands run
//! with a deadline, so a frozen compositor or clipboard owner cannot hold a yap. They
//! come from the package's wrapper (`flake.nix`); a missing one is an error naming it.

use super::portal::{self, Key, Portal};
use super::{Desk, Window, kwin, serve};
use crate::{Error, Result};
use serde_json::Value;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// A bound for a pop-up that hangs, not for a busy machine.
const POPUP_CLOSES: Duration = Duration::from_secs(10);
const DEADLINE: Duration = Duration::from_secs(2);
/// A new offer waits until nobody has read it for this long (a clipboard history's reads), but no
/// longer than `OFFER_MAX`: that is the most a paste is held back.
const OFFER_QUIET: Duration = Duration::from_millis(80);
const OFFER_MAX: Duration = Duration::from_millis(300);
pub(super) const TEXT: &str = "text/plain;charset=utf-8";
/// KeePassXC offers this beside a password so clipboard history skips it.
pub(super) const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";

/// The desk of the running session. `reads` counts the reads of the text last offered, while
/// that offer is ours (see `serve`). `portal` is there when the compositor has no virtual
/// keyboard: the paste key goes through it, not through `wtype`.
pub struct WaylandDesk {
    reads: Option<Arc<AtomicU32>>,
    portal: Option<Portal>,
}

impl Default for WaylandDesk {
    fn default() -> Self {
        WaylandDesk {
            reads: None,
            portal: needs_portal(crate::wl::globals()).then(|| Portal::new(kde())),
        }
    }
}

/// The paste key goes through the portal only where the compositor has no virtual keyboard.
fn needs_portal(globals: crate::wl::Globals) -> bool {
    !globals.virtual_keyboard
}

fn kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| kwin::is_kde(&d))
}

struct Ran {
    ok: bool,
    stdout: Vec<u8>,
    stderr: String,
}

/// Run `cmd` with `stdin`, within the deadline. `capture` keeps stdout and stderr; without it
/// both are discarded (`wl-copy` leaves a server holding the pipes open).
fn run(cmd: &mut Command, stdin: Option<&[u8]>, capture: bool) -> Result<Ran> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let pipe = || {
        if capture {
            Stdio::piped()
        } else {
            Stdio::null()
        }
    };
    let mut child = cmd
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(pipe())
        .stderr(pipe())
        .spawn()
        .map_err(|e| Error::new(format!("{name}: {e}")))?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let data = data.to_vec();
        std::thread::spawn(move || {
            let _ = pipe.write_all(&data);
        });
    }
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let err = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let end = Instant::now() + DEADLINE;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(format!("{name}: no answer within 2 s")));
            }
            Err(e) => return Err(Error::new(format!("{name}: {e}"))),
        }
    };
    Ok(Ran {
        ok: status.success(),
        stdout: out.join().unwrap_or_default(),
        stderr: String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned(),
    })
}

/// The focused window from `hyprctl -j activewindow`: `{}` when none.
fn parse_hyprland(json: &str) -> Option<Window> {
    let v: Value = serde_json::from_str(json).ok()?;
    let text = |k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(Window {
        id: Some(text("stableId"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text("address")),
        class: text("class"),
    })
}

/// A key chord (`mods` as Hyprland names them, `key` a key name) as one Lua expression for
/// `hyprctl dispatch`: Hyprland checks the focused window and sends the chord in one evaluation,
/// straight to the window by stable id, so no wtype keymap is involved and a focus change in
/// between sends nothing (the reply then carries the error instead of `ok`). `None` unless `id`
/// is a Hyprland stable id (hex), so nothing else ever reaches the Lua; `mods` and `key` are this
/// file's own literals.
fn hypr_chord(mods: &str, key: &str, id: &str) -> Option<String> {
    let hex = !id.is_empty() && id.len() <= 16 && id.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| {
        format!(
            "(function() local w = hl.get_active_window(); \
             if not w or w.stable_id ~= \"{id}\" then error(\"focus-moved\") end; \
             return hl.dsp.send_shortcut({{ mods = \"{mods}\", key = \"{key}\", window = \"stableid:{id}\" }}) end)()"
        )
    })
}

/// Send the chord on Hyprland when `window` is a stable id there; `None` means it was not sent
/// this way (another compositor, or no id) and the caller types it with wtype.
fn hypr_send(mods: &str, key: &str, window: Option<&str>) -> Option<Result<()>> {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    let lua = window.and_then(|id| hypr_chord(mods, key, id))?;
    Some(
        run(Command::new("hyprctl").args(["dispatch", &lua]), None, true).and_then(|ran| {
            let reply = String::from_utf8_lossy(&ran.stdout);
            if reply.trim() == "ok" {
                Ok(())
            } else {
                Err(Error::new(format!("hyprctl: {}", reply.trim())))
            }
        }),
    )
}

/// The focused window from `swaymsg -t get_tree`: the leaf with `focused: true`.
fn parse_sway(json: &str) -> Option<Window> {
    fn find(node: &Value) -> Option<Window> {
        if node.get("focused").and_then(Value::as_bool) == Some(true) && node.get("pid").is_some() {
            let class = node
                .get("app_id")
                .and_then(Value::as_str)
                .or_else(|| {
                    node.pointer("/window_properties/class")
                        .and_then(Value::as_str)
                })
                .unwrap_or_default();
            return Some(Window {
                id: node.get("id")?.to_string(),
                class: class.to_string(),
            });
        }
        ["nodes", "floating_nodes"]
            .iter()
            .filter_map(|k| node.get(k)?.as_array())
            .flatten()
            .find_map(find)
    }
    let tree: Value = serde_json::from_str(json).ok()?;
    // A workspace with no window focused is a window with an empty id.
    Some(find(&tree).unwrap_or(Window {
        id: String::new(),
        class: String::new(),
    }))
}

/// The focused window from `niri msg --json focused-window`: one object, `null` when none.
fn parse_niri(json: &str) -> Option<Window> {
    let v: Value = serde_json::from_str(json).ok()?;
    Some(Window {
        id: v
            .get("id")
            .and_then(Value::as_u64)
            .map(|id| id.to_string())
            .unwrap_or_default(),
        class: v
            .get("app_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    })
}

impl Desk for WaylandDesk {
    fn focused(&mut self) -> Option<Window> {
        let (mut cmd, parse): (Command, fn(&str) -> Option<Window>) =
            if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
                let mut c = Command::new("hyprctl");
                c.args(["-j", "activewindow"]);
                (c, parse_hyprland)
            } else if std::env::var_os("SWAYSOCK").is_some() {
                let mut c = Command::new("swaymsg");
                c.args(["-r", "-t", "get_tree"]);
                (c, parse_sway)
            } else if std::env::var_os("NIRI_SOCKET").is_some() {
                let mut c = Command::new("niri");
                c.args(["msg", "--json", "focused-window"]);
                (c, parse_niri)
            } else if kde() {
                return kwin::focused(DEADLINE);
            } else {
                return None;
            };
        let ran = run(&mut cmd, None, true).ok().filter(|r| r.ok)?;
        parse(&String::from_utf8_lossy(&ran.stdout))
    }

    fn set(&mut self, text: &str, sensitive: bool) -> Result<()> {
        copy(sensitive, |mark| {
            let mut cmd = Command::new("wl-copy");
            cmd.args(mark).args(["--type", TEXT]);
            Ok(run(&mut cmd, Some(text.as_bytes()), false)?.ok)
        })
    }

    /// Served from here when the compositor has data-control, so the reads can be counted; else
    /// by `wl-copy`, and the paste cannot be told from nothing.
    fn offer(&mut self, text: &str) -> Result<()> {
        // An ordinary pop-up window (GNOME) has the keyboard until it is closed: the paste key
        // sent before that would go to it.
        let end = Instant::now() + POPUP_CLOSES;
        while crate::wl::POPUP_HAS_KEYBOARD.load(Ordering::SeqCst) {
            if Instant::now() >= end {
                return Err(Error::new("the pop-up did not close"));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.reads = serve::offer(text).ok();
        let Some(reads) = &self.reads else {
            return self.set(text, true);
        };
        // A clipboard history reads a new offer on its own time. Let those reads come before the
        // paste key, so the count the typist takes next holds them and they do not pass for it.
        settled(
            || reads.load(Ordering::SeqCst),
            std::thread::sleep,
            OFFER_QUIET,
            OFFER_MAX,
        );
        Ok(())
    }

    fn reads(&mut self) -> Option<u32> {
        self.reads.as_ref().map(|r| r.load(Ordering::SeqCst))
    }

    fn refused(&self) -> Option<&'static str> {
        self.portal.as_ref().and_then(Portal::why)
    }

    fn paste(&mut self, shift: bool, window: Option<&str>) -> Result<()> {
        let mods = if shift { "CTRL SHIFT" } else { "CTRL" };
        if let Some(sent) = hypr_send(mods, "V", window) {
            return sent;
        }
        if let Some(portal) = &mut self.portal {
            let mods: &[Key] = if shift {
                &[Key::Ctrl, Key::Shift]
            } else {
                &[Key::Ctrl]
            };
            return portal.send(&portal::chord(mods, Key::V));
        }
        wtype(Command::new("wtype").args(paste_keys(shift)))
    }
}

/// Copy by `wl_copy`, which is given its options and says whether the words were taken. The mark
/// `--sensitive` came with wl-clipboard 2.3.0; an older one, such as Ubuntu 26.04's, ends with an
/// error on it and copies nothing. Then the words go without it: a history that may keep them is
/// better than a yap that is never typed.
fn copy(sensitive: bool, mut wl_copy: impl FnMut(&[&str]) -> Result<bool>) -> Result<()> {
    if (sensitive && matches!(wl_copy(&["--sensitive"]), Ok(true))) || wl_copy(&[])? {
        Ok(())
    } else {
        Err(Error::new("wl-copy failed"))
    }
}

/// Watch `read` in steps of 10 ms (`wait` passes each) until it has held still for `quiet`, or
/// `max` has passed; the last value. The time is the steps counted, so a test needs no clock.
fn settled(
    mut read: impl FnMut() -> u32,
    mut wait: impl FnMut(Duration),
    quiet: Duration,
    max: Duration,
) -> u32 {
    let step = Duration::from_millis(10);
    let (mut last, mut still, mut total) = (read(), Duration::ZERO, Duration::ZERO);
    while still < quiet && total < max {
        wait(step);
        total += step;
        match read() {
            n if n != last => (last, still) = (n, Duration::ZERO),
            _ => still += step,
        }
    }
    last
}

/// Ctrl+V or Ctrl+Shift+V as `wtype` takes it. No Enter, here or after: in a terminal it would run
/// what was heard before the person has read it.
fn paste_keys(shift: bool) -> &'static [&'static str] {
    if shift {
        &[
            "-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl",
        ]
    } else {
        &["-M", "ctrl", "-k", "v", "-m", "ctrl"]
    }
}

fn wtype(cmd: &mut Command) -> Result<()> {
    let ran = run(cmd, None, true)?;
    if ran.ok {
        Ok(())
    } else {
        Err(Error::new(format!("wtype: {}", ran.stderr.trim())))
    }
}

#[cfg(test)]
mod tests {
    use crate::wl::Globals;

    #[test]
    fn a_wl_copy_that_does_not_know_the_mark_is_asked_again_without_it() {
        for (sensitive, knows, asked) in [
            (true, true, vec!["--sensitive"]),
            (true, false, vec!["--sensitive", ""]),
            (false, false, vec![""]),
        ] {
            let mut seen = vec![];
            let copied = super::copy(sensitive, |mark| {
                seen.push(mark.concat());
                Ok(mark.is_empty() || knows)
            });
            assert!(copied.is_ok());
            assert_eq!(seen, asked);
        }
        assert!(super::copy(true, |_| Ok(false)).is_err());
    }

    #[test]
    fn only_a_compositor_without_a_virtual_keyboard_types_through_the_portal() {
        let vk = "zwp_virtual_keyboard_manager_v1";
        for (desktop, interfaces, portal) in [
            (
                "sway, niri, hyprland",
                vec!["zwlr_layer_shell_v1", vk],
                false,
            ),
            ("kde", vec!["zwlr_layer_shell_v1"], true),
            ("gnome", vec!["xdg_wm_base"], true),
        ] {
            assert_eq!(
                super::needs_portal(Globals::of(interfaces)),
                portal,
                "{desktop}"
            );
        }
    }

    #[test]
    fn a_late_reader_is_waited_for_and_a_chatty_one_is_bounded() {
        // A history that reads 40 ms after the offer is in the count, and nothing more follows.
        let mut calls = 0;
        let late = settled(
            || {
                calls += 1;
                u32::from(calls > 5)
            },
            |_| {},
            Duration::from_millis(80),
            Duration::from_millis(300),
        );
        assert_eq!(late, 1);
        // No reader at all: the count is 0 and the wait is the quiet time, not the maximum.
        let mut waited = Duration::ZERO;
        assert_eq!(
            settled(
                || 0,
                |d| waited += d,
                Duration::from_millis(80),
                Duration::from_millis(300)
            ),
            0
        );
        assert_eq!(waited, Duration::from_millis(80));
        // A reader that never stops cannot hold the paste past the maximum.
        let (mut n, mut waited) = (0, Duration::ZERO);
        settled(
            || {
                n += 1;
                n
            },
            |d| waited += d,
            Duration::from_millis(80),
            Duration::from_millis(300),
        );
        assert_eq!(waited, Duration::from_millis(300));
    }

    use super::*;

    #[test]
    fn a_paste_presses_v_once_and_nothing_else_so_never_enter() {
        for (shift, mods) in [(false, vec!["ctrl"]), (true, vec!["ctrl", "shift"])] {
            let keys = paste_keys(shift).chunks(2).collect::<Vec<_>>();
            let all = |flag| keys.iter().filter(move |k| k[0] == flag).map(|k| k[1]);
            assert_eq!(all("-k").collect::<Vec<_>>(), ["v"]);
            assert_eq!(all("-M").collect::<Vec<_>>(), mods);
            assert_eq!(all("-m").rev().collect::<Vec<_>>(), mods, "all let go");
            assert_eq!(keys.len(), 1 + 2 * mods.len());
        }
    }

    #[test]
    fn the_hyprland_chord_names_its_window_and_refuses_odd_ids() {
        let lua = hypr_chord("CTRL SHIFT", "V", "1f3a").unwrap();
        assert!(lua.contains(r#"mods = "CTRL SHIFT", key = "V", window = "stableid:1f3a""#));
        assert!(lua.contains(r#"w.stable_id ~= "1f3a""#));
        for bad in ["", "0x55", r#"1"); os.exit() --"#, "12345678901234567"] {
            assert_eq!(hypr_chord("CTRL", "V", bad), None, "{bad:?}");
        }
    }

    #[test]
    fn hyprland_reports_the_stable_id_else_the_address_and_class() {
        let w = parse_hyprland(r#"{"address":"0x55","class":"foot","title":"x"}"#).unwrap();
        assert_eq!((w.id.as_str(), w.class.as_str()), ("0x55", "foot"));
        let w = parse_hyprland(r#"{"address":"0x55","stableId":"1f3a","class":"foot"}"#).unwrap();
        assert_eq!(w.id, "1f3a");
        assert_eq!(parse_hyprland("{}").unwrap().id, "");
        assert_eq!(parse_hyprland("not json"), None);
    }

    #[test]
    fn sway_reports_the_focused_leaf() {
        let tree = r#"{"id":1,"focused":false,"nodes":[{"id":2,"focused":false,"nodes":[
            {"id":3,"focused":false,"pid":9,"app_id":"foot","nodes":[]},
            {"id":4,"focused":true,"pid":10,"app_id":null,
             "window_properties":{"class":"Gedit"},"nodes":[]}]}],"floating_nodes":[]}"#;
        let w = parse_sway(tree).unwrap();
        assert_eq!((w.id.as_str(), w.class.as_str()), ("4", "Gedit"));
        let none = r#"{"id":1,"focused":true,"nodes":[],"floating_nodes":[]}"#;
        assert_eq!(parse_sway(none).unwrap().id, "");
    }

    #[test]
    fn niri_reports_the_focused_window() {
        // A reply recorded from niri 26.04 with a zenity window focused.
        let reply = r#"{"id":2,"title":"field","app_id":"zenity","pid":18940,"workspace_id":1,"is_focused":true,"is_floating":true,"is_urgent":false,"layout":{"pos_in_scrolling_layout":null,"tile_size":[300.0,247.0],"window_size":[300,247],"tile_pos_in_workspace_view":[488.0,223.0],"window_offset_in_tile":[0.0,0.0]},"focus_timestamp":{"secs":556,"nanos":477523583}}"#;
        let w = parse_niri(reply).unwrap();
        assert_eq!((w.id.as_str(), w.class.as_str()), ("2", "zenity"));
        // No window focused: a window with an empty id, as on the other desks.
        assert_eq!(parse_niri("null").unwrap().id, "");
        assert_eq!(parse_niri("not json"), None);
    }
}
