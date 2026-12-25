//! The double-tap-Super rule, in one place so a compositor bind only reports key events
//! (`taptoyap tap down|up <ms>`). One tap ends a listening yap, but not in its first moment
//! (`core::GESTURE`); two within `WINDOW` start one.
//! A tap is Super going up `HOLD` or less after it went down; the bind skips `tap up` when Super
//! was used with another key or a mouse button.
//!
//! Each event carries its own stamp, in ms since boot: the client's process start time,
//! which is when the compositor forked it. Processes a burst forks reach the socket in any order
//! (measured), so an arrival time means nothing: an up pairs with the newest down at or before
//! its stamp, an up that has no down yet waits, and a tap pairs with another within `WINDOW`
//! on either side of it. This is pure state; the core passes whether it is listening.

use std::time::Duration;

/// Longest press that still counts as a tap.
pub const HOLD: Duration = Duration::from_millis(300);
/// Longest gap between two taps (release to release) that starts a yap.
pub const WINDOW: Duration = Duration::from_millis(400);
/// How long a stamp is kept, counted back from the newest one seen.
const KEEP: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Tap {
    downs: Vec<u64>,
    /// Ups that have no down yet: a long hold, or a down still on its way.
    ups: Vec<u64>,
    /// Taps (their up stamps) waiting for a partner.
    taps: Vec<u64>,
    newest: u64,
}

impl Tap {
    /// Super went down at `ms`. The stamp of the tap with which the yap toggles, if it does.
    pub fn down(&mut self, ms: u64, listening: bool) -> Option<u64> {
        self.downs.push(ms);
        self.settle(ms, listening)
    }

    /// Super went up at `ms`. As for `down`.
    pub fn up(&mut self, ms: u64, listening: bool) -> Option<u64> {
        self.ups.push(ms);
        self.settle(ms, listening)
    }

    /// Another key took part: forget every press and tap so far. Only macOS says so; elsewhere the
    /// bind leaves out the `up`.
    pub fn cancel(&mut self) {
        (self.downs, self.ups, self.taps) = Default::default();
    }

    /// Pair ups with downs, oldest up first, and taps with each other. Stops at the first toggle,
    /// since `listening` is then stale; what is left pairs on the next event.
    fn settle(&mut self, stamp: u64, listening: bool) -> Option<u64> {
        self.newest = self.newest.max(stamp);
        let floor = self.newest.saturating_sub(KEEP.as_millis() as u64);
        for v in [&mut self.downs, &mut self.ups, &mut self.taps] {
            v.retain(|&t| t >= floor);
        }
        self.ups.sort_unstable();
        while let Some(i) = self.ups.iter().position(|&u| self.pair(u).is_some()) {
            // The down stays: an up that paired with an older press because its own had not
            // arrived must not leave that press's up with nothing.
            let up = self.ups.remove(i);
            let toggled = self.tap(up, listening);
            if toggled.is_some() {
                return toggled;
            }
        }
        None
    }

    /// The newest down at or before `up`, if within `HOLD`.
    fn pair(&self, up: u64) -> Option<u64> {
        let down = self.downs.iter().copied().filter(|&d| d <= up).max()?;
        (up - down <= HOLD.as_millis() as u64).then_some(down)
    }

    /// A tap at `ms`: while listening it ends the yap; otherwise a tap within `WINDOW` of another
    /// (before or after it) starts one, at the later of the two, and both are used up.
    fn tap(&mut self, ms: u64, listening: bool) -> Option<u64> {
        if listening {
            self.taps.clear();
            return Some(ms);
        }
        let window = WINDOW.as_millis() as u64;
        match self.taps.iter().position(|&t| t.abs_diff(ms) <= window) {
            Some(i) => Some(self.taps.remove(i).max(ms)),
            None => {
                self.taps.push(ms);
                None
            }
        }
    }
}

/// Says why two presses that look like a double tap started nothing, so that the log can tell a slow
/// hand from another program. It is fed what `Tap` is fed, in the order it happened, which only macOS
/// gives; it holds times and never learns a key.
#[derive(Default)]
pub struct Missed {
    down: Option<u64>,
    /// The press before: when it went up, and for how long it was held.
    before: Option<(u64, u64)>,
    /// Something else was pressed since then.
    between: bool,
}

/// Two presses further apart than this, or one held longer, were no try at a tap.
const TRIED: u64 = 1000;

impl Missed {
    pub fn down(&mut self, ms: u64) {
        self.down = Some(ms);
    }

    /// Another key took part: in a press, that was a shortcut; else it came between two.
    pub fn cancel(&mut self) {
        if self.down.take().is_some() {
            self.before = None;
        }
        self.between = true;
    }

    /// The key went up at `ms`; `counted` when that toggled a yap, `listening` when one ran before.
    pub fn up(&mut self, ms: u64, counted: bool, listening: bool) -> Option<String> {
        let held = ms.saturating_sub(self.down.take()?);
        let between = std::mem::take(&mut self.between);
        let before = self.before.replace((ms, held));
        if counted {
            self.before = None;
            return None;
        }
        let (hold, window) = (HOLD.as_millis() as u64, WINDOW.as_millis() as u64);
        if held > TRIED {
            return None;
        }
        if listening {
            return Some(format!(
                "a tap that should end a yap was held {held} ms, {hold} is the most"
            ));
        }
        let (up, first) =
            before.filter(|&(up, first)| ms.abs_diff(up) <= TRIED && first <= TRIED)?;
        let why = if between {
            "another key or a click came between".to_string()
        } else if held.max(first) > hold {
            format!("one was held {} ms, {hold} is the most", held.max(first))
        } else {
            format!(
                "they were {} ms apart, {window} is the most",
                ms.abs_diff(up)
            )
        };
        Some(format!("two taps started nothing: {why}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is said at each up of these presses: (down, up, something pressed before the down, during it).
    fn missed(presses: &[(u64, u64, bool, bool)]) -> Vec<Option<String>> {
        let (mut tap, mut missed) = (Tap::default(), Missed::default());
        presses
            .iter()
            .map(|&(down, up, before, during)| {
                if before {
                    tap.cancel();
                    missed.cancel();
                }
                tap.down(down, false);
                missed.down(down);
                if during {
                    tap.cancel();
                    missed.cancel();
                }
                let counted = tap.up(up, false).is_some();
                missed.up(up, counted, false)
            })
            .collect()
    }

    #[test]
    fn a_double_tap_that_did_not_count_says_why_and_shortcuts_say_nothing() {
        let last = |presses: &[_]| missed(presses).pop().unwrap().unwrap_or_default();
        assert_eq!(last(&[(0, 80, false, false), (200, 280, false, false)]), "");
        assert!(
            last(&[(0, 80, false, false), (500, 580, false, false)])
                .ends_with("500 ms apart, 400 is the most")
        );
        assert!(
            last(&[(0, 80, false, false), (200, 540, false, false)])
                .ends_with("held 340 ms, 300 is the most")
        );
        assert!(last(&[(0, 80, false, false), (200, 280, true, false)]).ends_with("came between"));
        // Copy, then paste; a tap, then a shortcut; two taps far apart.
        assert_eq!(
            missed(&[(0, 80, false, true), (200, 280, false, true)]),
            [None, None]
        );
        assert_eq!(
            missed(&[(0, 80, false, false), (200, 280, false, true)]),
            [None, None]
        );
        assert_eq!(
            missed(&[(0, 80, false, false), (3000, 3080, false, false)]),
            [None, None]
        );
    }

    #[test]
    fn a_long_press_that_should_end_a_yap_is_said() {
        let mut missed = Missed::default();
        missed.down(0);
        assert!(missed.up(350, false, true).unwrap().contains("held 350 ms"));
    }

    #[derive(Clone, Copy)]
    enum E {
        Down(u64),
        Up(u64),
    }
    use E::{Down, Up};

    /// Feed events in arrival order, never listening; the stamps of the taps that toggled the yap.
    fn run(events: &[E]) -> Vec<u64> {
        let mut t = Tap::default();
        events
            .iter()
            .filter_map(|&e| match e {
                Down(ms) => t.down(ms, false),
                Up(ms) => t.up(ms, false),
            })
            .collect()
    }

    #[test]
    fn two_taps_within_400_ms_release_to_release_start() {
        assert_eq!(run(&[Down(0), Up(80), Down(200), Up(280)]), [280]);
        assert_eq!(run(&[Down(0), Up(50), Down(400), Up(450)]), [450]);
        assert_eq!(run(&[Down(0), Up(50), Down(401), Up(451)]), [] as [u64; 0]);
    }

    #[test]
    fn a_pair_is_used_up_by_its_start() {
        assert_eq!(
            run(&[Down(0), Up(50), Down(100), Up(150), Down(200), Up(250)]),
            [150]
        );
    }

    #[test]
    fn one_tap_while_listening_ends() {
        let mut t = Tap::default();
        assert_eq!(t.down(0, true), None);
        assert_eq!(t.up(80, true), Some(80));
        // and it left no first tap behind
        assert_eq!(t.down(100, false), None);
        assert_eq!(t.up(180, false), None);
    }

    #[test]
    fn a_long_hold_is_no_tap() {
        let mut t = Tap::default();
        assert_eq!(t.down(0, true), None);
        assert_eq!(t.up(301, true), None);
        assert_eq!(t.down(400, false), None);
        assert_eq!(t.up(701, false), None);
        assert_eq!(t.down(800, false), None);
        assert_eq!(t.up(850, false), None); // the holds were no first tap: this is one
        assert_eq!(t.down(1000, true), None);
        assert_eq!(t.up(1300, true), Some(1300)); // 300 ms still counts
    }

    #[test]
    fn a_burst_that_arrives_in_order_or_scrambled_starts_once() {
        // down1 up1 down2 up2, stamped by their processes' start times.
        let (d1, u1, d2, u2) = (Down(0), Up(60), Down(180), Up(250));
        for order in [
            [d1, u1, d2, u2],
            [d1, d2, u1, u2], // the second press arrives before the first release
            [d2, d1, u2, u1],
            [u1, d1, u2, d2], // each up before its own down
            [u2, u1, d2, d1],
            [d2, u2, d1, u1],
            [u2, d1, u1, d2], // up2 meets down1 first, in reach of it: up1 must still count
        ] {
            assert_eq!(run(&order), [250]);
        }
    }

    #[test]
    fn an_up_that_arrives_before_its_down_waits_for_it() {
        // The up is parked, resolved by its down as the first tap, and the second tap starts.
        assert_eq!(run(&[Up(80), Down(0), Down(200), Up(280)]), [280]);
    }

    #[test]
    fn an_up_takes_the_newest_down_before_it_not_the_newest_to_arrive() {
        // down2 (stamped 200) arrives first; up1 (60) must still pair with down1 (0).
        assert_eq!(run(&[Down(200), Down(0), Up(60), Up(250)]), [250]);
    }

    #[test]
    fn a_super_key_use_leaves_a_down_with_no_up_and_the_next_press_is_clean() {
        // Super+key: no release bind fires, so down(0) has no up.
        assert_eq!(
            run(&[Down(0), Down(1000), Up(1050), Down(1100), Up(1150)]),
            [1150]
        );
    }

    #[test]
    fn stamps_are_dropped_after_five_seconds() {
        let mut t = Tap::default();
        t.up(10, false); // an up that never gets its down
        t.down(6000, false);
        assert!(t.ups.is_empty());
        assert_eq!(t.up(6050, false), None);
        assert_eq!(t.down(9000, false), None); // 3 s after the first tap: no pair
        assert_eq!(t.up(9050, false), None);
    }
}
