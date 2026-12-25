//! Where the pointer is and how large the focused monitor is, asked of Hyprland on its own socket:
//! the Full pop-up's figure looks toward the pointer, and the settings panel fits the monitor.
//! Nothing else is read, nothing is kept or logged, and without Hyprland or on any error there is
//! no answer: the figure faces front and the panel takes a height that fits a small screen.

use super::full::HEIGHT;
use super::popup::BOTTOM_MARGIN;
use serde_json::Value;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

/// One request to Hyprland's command socket, its whole reply.
fn ask(request: &str) -> Option<String> {
    let mut path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    path.push("hypr");
    path.push(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?);
    path.push(".socket.sock");
    let mut socket = UnixStream::connect(path).ok()?;
    let bound = Some(Duration::from_millis(30));
    socket.set_read_timeout(bound).ok()?;
    socket.set_write_timeout(bound).ok()?;
    socket.write_all(request.as_bytes()).ok()?;
    let mut reply = String::new();
    socket.read_to_string(&mut reply).ok()?;
    Some(reply)
}

/// Where the pointer is across one yap. The pop-up sits on the monitor that was focused when the
/// yap began, so that monitor is asked for once and kept; only the cursor is asked for after that.
#[derive(Default)]
pub struct Pointer {
    /// The pop-up's centre in Hyprland's logical x and y.
    centre: Option<(f64, f64)>,
}

impl Pointer {
    /// How many pixels right of and below the pop-up's centre the pointer is (negative: left,
    /// above). With no answer for the monitor (Hyprland said nothing yet) it is asked again on the
    /// next call.
    pub fn offset(&mut self) -> Option<(f32, f32)> {
        let (x, y) = cursor(&ask("j/cursorpos")?)?;
        if self.centre.is_none() {
            self.centre = Some(focused_centre(&focused_size(&ask("j/monitors")?)?));
        }
        let (cx, cy) = self.centre?;
        Some(((x - cx) as f32, (y - cy) as f32))
    }
}

fn cursor(cursor: &str) -> Option<(f64, f64)> {
    let cursor: Value = serde_json::from_str(cursor).ok()?;
    Some((cursor["x"].as_f64()?, cursor["y"].as_f64()?))
}

/// A monitor as the layout sees it: where it starts and how large it is, in logical pixels, turned
/// as it is shown.
struct Screen {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// The focused monitor in `monitors`. Hyprland lists its size in physical pixels, as the mode has
/// it and not as it is turned, beside its scale and transform: an odd transform (90 or 270 degrees,
/// flipped or not) lays the monitor on its side.
fn focused_size(monitors: &str) -> Option<Screen> {
    let monitors: Value = serde_json::from_str(monitors).ok()?;
    let monitor = monitors
        .as_array()?
        .iter()
        .find(|m| m["focused"].as_bool() == Some(true))?;
    let scale = monitor["scale"]
        .as_f64()
        .filter(|s| *s > 0.0)
        .unwrap_or(1.0);
    let (width, height) = (monitor["width"].as_f64()?, monitor["height"].as_f64()?);
    let (width, height) = match monitor["transform"].as_u64() {
        Some(1 | 3 | 5 | 7) => (height, width),
        _ => (width, height),
    };
    Some(Screen {
        x: monitor["x"].as_f64()?,
        y: monitor["y"].as_f64()?,
        width: width / scale,
        height: height / scale,
    })
}

/// How tall the focused monitor is in logical pixels, or `None` without an answer.
pub fn focused_height() -> Option<f32> {
    Some(focused_size(&ask("j/monitors")?)?.height as f32)
}

/// The centre of the pop-up on `screen`: its horizontal middle, and a card's half height above the
/// margin at its foot.
fn focused_centre(screen: &Screen) -> (f64, f64) {
    let foot = screen.y + screen.height;
    (
        screen.x + screen.width / 2.0,
        foot - f64::from(BOTTOM_MARGIN) - f64::from(HEIGHT) / 2.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_is_the_focused_monitors_in_logical_pixels() {
        let monitors = r#"[
            {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0, "focused": false},
            {"x": 1920, "y": 0, "width": 3840, "height": 2160, "scale": 2.0, "focused": true}]"#;
        // 1920 + 3840 / 2 / 2 = 2880 across; 2160 / 2 less the margin and half the card down.
        let foot = 1080.0 - f64::from(BOTTOM_MARGIN) - f64::from(HEIGHT) / 2.0;
        let screen = focused_size(monitors).unwrap();
        assert_eq!(focused_centre(&screen), (2880.0, foot));
        assert!(focused_size("not json").is_none());
        assert!(focused_size(r#"[{"x": 0, "focused": false}]"#).is_none());
        assert!(focused_size(r#"[{"x": 0, "focused": true}]"#).is_none());
    }

    #[test]
    fn a_monitor_on_its_side_swaps_its_width_and_height() {
        let monitor = |transform: u32| {
            let monitors = format!(
                r#"[{{"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0,
                    "transform": {transform}, "focused": true}}]"#
            );
            let screen = focused_size(&monitors).unwrap();
            (screen.width, screen.height)
        };
        for upright in [0, 2, 4, 6] {
            assert_eq!(monitor(upright), (1920.0, 1080.0), "transform {upright}");
        }
        for sideways in [1, 3, 5, 7] {
            assert_eq!(monitor(sideways), (1080.0, 1920.0), "transform {sideways}");
        }
        // A sideways monitor's pop-up sits on the foot of its turned height.
        let sideways = focused_size(
            r#"[{"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 1.0,
                 "transform": 3, "focused": true}]"#,
        )
        .unwrap();
        let foot = 1920.0 - f64::from(BOTTOM_MARGIN) - f64::from(HEIGHT) / 2.0;
        assert_eq!(focused_centre(&sideways), (540.0, foot));
    }

    #[test]
    fn the_cursor_is_its_x_and_y() {
        assert_eq!(cursor(r#"{"x": 2000, "y": 10}"#), Some((2000.0, 10.0)));
        assert_eq!(cursor(r#"{"y": 10}"#), None);
    }
}
