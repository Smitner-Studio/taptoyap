//! Which input devices are earbuds, and what a press looks like. No device is opened here: the
//! decision reads sysfs (`/sys/class/input/eventN/device/{id/bustype,name,capabilities/key}`), so
//! a keyboard or mouse is never touched, only listed.
//!
//! BlueZ turns an earbud's AVRCP key presses into a uinput device on the Bluetooth bus, named
//! "<device> (AVRCP)", that sends `KEY_PLAYCD` for play and `KEY_PAUSECD` for pause (bluez
//! 5.87). A Bluetooth *keyboard* sits on the same bus and its Consumer Control node sends
//! `KEY_PLAYPAUSE`: that is "the media keys on the keyboard" and must never start a yap or be
//! grabbed. So a device counts only on the Bluetooth bus, named " (AVRCP)", with one of the
//! two AVRCP keys.

use std::fs;
use std::path::{Path, PathBuf};

/// `BUS_BLUETOOTH` in linux/input.h.
const BUS_BLUETOOTH: u64 = 0x05;
const EV_KEY: u16 = 1;
const KEY_PLAYCD: u16 = 200;
const KEY_PAUSECD: u16 = 201;
const TAP_KEYS: [u16; 2] = [KEY_PLAYCD, KEY_PAUSECD];

/// The size of one `struct input_event` as the kernel writes it.
pub const EVENT_SIZE: usize = std::mem::size_of::<libc::input_event>();

fn read_str(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// sysfs prints a key bitmap as space-separated hex words of `unsigned long`, most significant
/// first. Only 64-bit targets are built (flake.nix), so a word is 64 keys.
fn has_key(bitmap: &str, key: usize) -> bool {
    let words: Vec<&str> = bitmap.split_whitespace().collect();
    let Some(word) = key
        .checked_div(64)
        .and_then(|i| words.len().checked_sub(1 + i))
        .and_then(|i| words.get(i))
    else {
        return false;
    };
    u64::from_str_radix(word, 16).is_ok_and(|w| w >> (key % 64) & 1 == 1)
}

/// Is `/sys/class/input/<event>` a Bluetooth earbud's key device?
pub fn is_earbud(sys: &Path, event: &str) -> bool {
    let dev = sys.join("class/input").join(event).join("device");
    let bus = read_str(&dev.join("id/bustype")).and_then(|s| u64::from_str_radix(&s, 16).ok());
    if bus != Some(BUS_BLUETOOTH) {
        return false;
    }
    if !read_str(&dev.join("name")).is_some_and(|n| n.ends_with(" (AVRCP)")) {
        return false;
    }
    let Some(keys) = read_str(&dev.join("capabilities/key")) else {
        return false;
    };
    TAP_KEYS.iter().any(|&k| has_key(&keys, k.into()))
}

/// The event nodes in `dev_dir` that are earbuds, sorted.
pub fn earbuds(dev_dir: &Path, sys: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dev_dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix("event")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                && is_earbud(sys, &name)
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// Presses of a tap key in a buffer of raw `input_event`s (a key down only: value 1).
pub fn presses(buf: &[u8]) -> usize {
    let tv = std::mem::size_of::<libc::timeval>();
    let (events, _) = buf.as_chunks::<EVENT_SIZE>();
    events
        .iter()
        .filter(|ev| {
            let kind = u16::from_ne_bytes([ev[tv], ev[tv + 1]]);
            let code = u16::from_ne_bytes([ev[tv + 2], ev[tv + 3]]);
            let value = i32::from_ne_bytes([ev[tv + 4], ev[tv + 5], ev[tv + 6], ev[tv + 7]]);
            kind == EV_KEY && value == 1 && TAP_KEYS.contains(&code)
        })
        .count()
}

#[cfg(test)]
pub fn event_bytes(kind: u16, code: u16, value: i32) -> Vec<u8> {
    let mut b = vec![0u8; EVENT_SIZE];
    let tv = std::mem::size_of::<libc::timeval>();
    b[tv..tv + 2].copy_from_slice(&kind.to_ne_bytes());
    b[tv + 2..tv + 4].copy_from_slice(&code.to_ne_bytes());
    b[tv + 4..tv + 8].copy_from_slice(&value.to_ne_bytes());
    b
}

#[cfg(test)]
pub const PLAY: u16 = KEY_PLAYCD;

#[cfg(test)]
pub mod testing {
    use super::*;

    /// A fake `/sys/class/input/<event>/device` with a name, a bus and a key bitmap.
    pub fn fake(sys: &Path, event: &str, name: &str, bustype: &str, keys: &str) {
        let dev = sys.join("class/input").join(event).join("device");
        fs::create_dir_all(dev.join("id")).unwrap();
        fs::create_dir_all(dev.join("capabilities")).unwrap();
        fs::write(dev.join("name"), format!("{name}\n")).unwrap();
        fs::write(dev.join("id/bustype"), format!("{bustype}\n")).unwrap();
        fs::write(dev.join("capabilities/key"), format!("{keys}\n")).unwrap();
    }

    pub fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("taptoyap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{fake, scratch};
    use super::*;

    // KEY_PLAYCD is bit 200: word 3 from the right, bit 8. KEY_PLAYPAUSE (164) is word 2, bit 36.
    const AVRCP_KEYS: &str = "100 0 0 0";
    const PLAYPAUSE_ONLY: &str = "0 1000000000 0 0";
    const AIRPODS: &str = "AirPods Pro (AVRCP)";

    #[test]
    fn only_a_bluetooth_avrcp_device_is_an_earbud() {
        let sys = scratch("filter");
        fake(&sys, "event1", AIRPODS, "0005", AVRCP_KEYS);
        fake(&sys, "event2", AIRPODS, "0003", AVRCP_KEYS); // USB bus
        // A Bluetooth keyboard's Consumer Control node: play/pause, not named AVRCP.
        fake(&sys, "event3", "K380 Keyboard", "0005", PLAYPAUSE_ONLY);
        fake(&sys, "event4", AIRPODS, "0005", "0 0 0 40"); // no AVRCP key
        fake(&sys, "event5", AIRPODS, "0006", AVRCP_KEYS); // virtual bus
        fake(&sys, "event6", "Some Keyboard", "0005", AVRCP_KEYS); // not named AVRCP
        fake(&sys, "event7", AIRPODS, "0005", PLAYPAUSE_ONLY); // AVRCP never sends it
        for (event, want) in [
            ("event1", true),
            ("event2", false),
            ("event3", false),
            ("event4", false),
            ("event5", false),
            ("event6", false),
            ("event7", false),
            ("event8", false), // not in sysfs at all
        ] {
            assert_eq!(is_earbud(&sys, event), want, "{event}");
        }
        fs::remove_dir_all(&sys).unwrap();
    }

    #[test]
    fn a_press_is_a_tap_key_going_down() {
        let mut buf = event_bytes(EV_KEY, KEY_PLAYCD, 1);
        buf.extend(event_bytes(EV_KEY, KEY_PLAYCD, 0)); // release
        buf.extend(event_bytes(EV_KEY, 30, 1)); // an A
        buf.extend(event_bytes(0, 0, 0)); // sync
        buf.extend(event_bytes(EV_KEY, KEY_PAUSECD, 1));
        assert_eq!(presses(&buf), 2);
    }
}
