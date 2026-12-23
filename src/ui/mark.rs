//! The one-colour mark of the tray and the menu bar: the app icon's lemon, whose mouth is shut
//! while idle and open while yapping, struck through while Off. Drawn here from circles, so there
//! is no image file and no image crate; the numbers are the icon's own (`share/macos/icon.svg`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Idle,
    /// The earbud's tap can start nothing now.
    Asleep,
    /// Mouth open, from 0 to `WIDE`.
    Yapping(u8),
    Off,
    /// macOS keeps something from the app.
    Problem,
}

/// The widest of the mouth's steps.
pub const WIDE: u8 = 3;

/// The step of the mouth for how far the feel has it open, 0.0 to 1.0.
pub fn mouth(level: f32) -> u8 {
    ((level - 0.3) / 0.45 * WIDE as f32)
        .round()
        .clamp(0.0, WIDE as f32) as u8
}

/// The icon's units to a side of the mark, a little more than the lemon is tall.
const SIDE: f32 = 800.0;
/// Line width, and the clear space on each side of the stroke while Off.
const LINE: f32 = 62.0;

/// How much of each pixel the mark covers, row by row, `n` to a side.
pub fn alpha(mark: Mark, n: usize) -> Vec<u8> {
    const SUB: usize = 4;
    let unit = SIDE / (n * SUB) as f32;
    let at = |i: usize| (i as f32 + 0.5) * unit - SIDE / 2.0;
    // Dimmer, to be told from Idle at a glance. Not by that alone: macOS dims every icon in the menu
    // bar of a display not in use.
    let full = if mark == Mark::Asleep { 160 } else { 255 };
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let hits = (0..SUB * SUB)
                .filter(|s| covers(mark, at(x * SUB + s % SUB), at(y * SUB + s / SUB)))
                .count();
            out.push((hits * full / (SUB * SUB)) as u8);
        }
    }
    out
}

/// Is the point in the mark? The lemon's upper end is a little longer than its lower one, so the
/// origin sits a little below the middle, and both ends keep the same distance from the edge.
fn covers(mark: Mark, x: f32, y: f32) -> bool {
    let y = y - 4.0;
    let outline = lemon(x, y, 0.0) && !lemon(x, y, LINE);
    match mark {
        Mark::Idle => outline || eyes(x, y) || line(x, y, (-96.0, 104.0), (96.0, 104.0)),
        // Lowered lids: the happy eyes upside down, and no mouth.
        Mark::Asleep => outline || eyes(x, -y - 112.0),
        Mark::Yapping(open) => {
            // The icon's mouth, half a circle under a straight lip, shallower in a quiet voice.
            let open = open.min(WIDE) as f32 / WIDE as f32;
            let mouth = y >= 0.0 && (x / 256.0).hypot(y / (64.0 + 192.0 * open)) <= 1.0;
            lemon(x, y, 0.0) && !mouth && !eyes(x, y)
        }
        Mark::Off => {
            let (a, b) = ((-310.0, -314.0), (310.0, 306.0));
            line(x, y, a, b) || (outline && ((x - y - 4.0) / 2f32.sqrt()).abs() > LINE * 1.4)
        }
        Mark::Problem => {
            outline || line(x, y, (0.0, -140.0), (0.0, 10.0)) || x.hypot(y - 142.0) <= LINE * 0.75
        }
    }
}

/// The closed, happy eyes: half a ring each, with round ends, a little closer together than the
/// icon's so they stay clear of the outline.
fn eyes(x: f32, y: f32) -> bool {
    const R: f32 = 64.0;
    let (x, y) = (x.abs() - 116.0, y + 72.0);
    let from_line = if y <= 0.0 {
        (x.hypot(y) - R).abs()
    } else {
        (x.abs() - R).hypot(y)
    };
    from_line <= LINE / 2.0
}

/// Within half a line's width of the segment from `a` to `b`.
fn line(x: f32, y: f32, a: (f32, f32), b: (f32, f32)) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let t = (((x - a.0) * dx + (y - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    (x - a.0 - t * dx).hypot(y - a.1 - t * dy) <= LINE / 2.0
}

/// Is the point inside the lemon, `inset` from its edge? A circle for each half of the body, a small
/// one for each end, and between them the hollow that a circle of `HOLLOW` touching both leaves.
fn lemon(x: f32, y: f32, inset: f32) -> bool {
    const BODY: f32 = 288.0;
    /// How far each half's centre is from the middle.
    const APART: f32 = 48.0;
    const HOLLOW: f32 = 192.0;
    let x = x.abs();
    if (x - APART).hypot(y) <= BODY - inset {
        return true;
    }
    let (end, r) = if y < 0.0 {
        (328.0, 56.0)
    } else {
        (328.0, 48.0)
    };
    let y = y.abs();
    if x.hypot(y - end) <= r - inset {
        return true;
    }
    // The hollow's centre, from its distances to the other two: `along` the line from the body's
    // centre to the end's, and `aside` from it.
    let (a, b): (f32, f32) = (BODY + HOLLOW, r + HOLLOW);
    let far = APART.hypot(end);
    let along = (a * a - b * b + far * far) / (2.0 * far);
    let aside = (a * a - along * along).sqrt();
    let cx = APART + (end * aside - APART * along) / far;
    let cy = (end * along + APART * aside) / far;
    // Between the two touching points, on the lemon's side of the hollow.
    let below_end = (y - end) * cx <= x * (cy - end);
    let above_body = y * (cx - APART) >= (x - APART) * cy;
    below_end && above_body && x < cx && (x - cx).hypot(y - cy) >= HOLLOW + inset
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(mark: Mark) -> u32 {
        alpha(mark, 36).iter().map(|&a| a as u32).sum()
    }

    #[test]
    fn the_mouth_opens_with_the_voice() {
        assert_eq!([0.0, 0.3, 0.6, 1.0].map(mouth), [0, 0, 2, WIDE]);
        for open in 0..WIDE {
            assert!(ink(Mark::Yapping(open)) > ink(Mark::Yapping(open + 1)));
        }
    }

    #[test]
    fn the_mark_keeps_clear_of_its_edges() {
        for mark in [
            Mark::Idle,
            Mark::Asleep,
            Mark::Yapping(WIDE),
            Mark::Off,
            Mark::Problem,
        ] {
            let a = alpha(mark, 36);
            assert!(
                (0..36).all(|i| a[i * 36] == 0 && a[i * 36 + 35] == 0),
                "{mark:?}"
            );
        }
    }
}
