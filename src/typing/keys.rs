//! The paste key where the compositor takes a virtual keyboard (Sway, niri, and a Hyprland that refuses the Lua): one of
//! our own, there for a single chord, so that nothing the person holds on theirs mixes in. Each key lies where a PC
//! keyboard has it: a program that speaks X11 took V for Escape from a map that had V alone, in Escape's place.

use super::portal::Key;
use super::serve::fail;
use crate::Result;
use crate::control::runtime_dir;
use crate::wl::Registry;
use ashpd::desktop::remote_desktop::KeyState;
use protocol::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use protocol::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use std::ffi::CStr;
use std::fs::File;
use std::os::fd::AsFd;
use std::path::Path;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, delegate_noop};

/// The protocol as `wayland-scanner` writes it, which writes those of the clipboard offer too.
mod protocol {
    #![allow(warnings, clippy::undocumented_unsafe_blocks)]
    use self::__interfaces::*;
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("src/typing/virtual-keyboard.xml");
    }
    wayland_scanner::generate_client_code!("src/typing/virtual-keyboard.xml");
}

/// V is V in it, whatever the person's layout has in that place.
const KEYMAP: &CStr = cr#"xkb_keymap {
    xkb_keycodes "paste" { minimum = 8; maximum = 255; <LCTL> = 37; <LFSH> = 50; <AB04> = 55; };
    xkb_types "paste" { include "complete" };
    xkb_compatibility "paste" { include "complete" };
    xkb_symbols "paste" {
        key <LCTL> { [ Control_L ] };
        key <LFSH> { [ Shift_L ] };
        key <AB04> { [ v, V ] };
        modifier_map Control { <LCTL> };
        modifier_map Shift { <LFSH> };
    };
};
"#;

/// The key's number on a PC keyboard, 8 less than in the map, and its bit among the modifiers.
fn place(key: Key) -> (u32, u32) {
    match key {
        Key::Ctrl => (29, 4),
        Key::Shift => (42, 1),
        Key::V => (47, 0),
    }
}

delegate_noop!(Registry: ignore WlSeat);
delegate_noop!(Registry: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Registry: ZwpVirtualKeyboardV1);

/// Press the chord. It waits for a compositor that hangs, as the clipboard offer before it does: a key told as not
/// pressed must not come later.
pub(super) fn press(chord: &[(Key, KeyState)]) -> Result<()> {
    let conn = Connection::connect_to_env().map_err(|e| fail("wayland", &e))?;
    let (globals, queue) =
        registry_queue_init::<Registry>(&conn).map_err(|e| fail("wayland", &e))?;
    let qh = queue.handle();
    let seat: WlSeat = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| fail("no seat", &e))?;
    let manager: ZwpVirtualKeyboardManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .map_err(|e| fail("no virtual keyboard", &e))?;
    let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
    let text = KEYMAP.to_bytes_with_nul();
    let path = Path::new(&runtime_dir().unwrap_or_default()).join("taptoyap.xkb");
    let map = std::fs::write(&path, text)
        .and_then(|()| File::open(&path))
        .map_err(|e| fail("key map", &e))?;
    keyboard.keymap(1, map.as_fd(), text.len() as u32);
    let mut held = 0;
    for &(key, state) in chord {
        let (number, modifier) = place(key);
        held ^= modifier;
        keyboard.key(0, number, state as u32);
        keyboard.modifiers(held, 0, 0, 0);
    }
    // Once the compositor answers it has had every key, and the keyboard may go.
    conn.roundtrip().map_err(|e| fail("wayland", &e))?;
    Ok(())
}
