//! The double-tap-Super rule, in one place so a compositor bind only reports key events
//! (`taptoyap tap down|up <ms>`). One tap ends a listening yap; two within `WINDOW` start one.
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
    /// Super went down at `ms`. True when the yap should toggle.
    pub fn down(&mut self, ms: u64, listening: bool) -> bool {
        self.downs.push(ms);
        self.settle(ms, listening)
    }

    /// Super went up at `ms`. True when the yap should toggle.
    pub fn up(&mut self, ms: u64, listening: bool) -> bool {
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
    fn settle(&mut self, stamp: u64, listening: bool) -> bool {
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
            if self.tap(up, listening) {
                return true;
            }
        }
        false
    }

    /// The newest down at or before `up`, if within `HOLD`.
    fn pair(&self, up: u64) -> Option<u64> {
        let down = self.downs.iter().copied().filter(|&d| d <= up).max()?;
        (up - down <= HOLD.as_millis() as u64).then_some(down)
    }

    /// A tap at `ms`: while listening it ends the yap; otherwise a tap within `WINDOW` of another
    /// (before or after it) starts one, and both are used up.
    fn tap(&mut self, ms: u64, listening: bool) -> bool {
        if listening {
            self.taps.clear();
            return true;
        }
        let window = WINDOW.as_millis() as u64;
        match self.taps.iter().position(|&t| t.abs_diff(ms) <= window) {
            Some(i) => {
                self.taps.remove(i);
                true
            }
            None => {
                self.taps.push(ms);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy)]
    enum E {
        Down(u64),
        Up(u64),
    }
    use E::{Down, Up};

    /// Feed events in arrival order, never listening; the stamps at which the yap toggled.
    fn run(events: &[E]) -> Vec<u64> {
        let mut t = Tap::default();
        let mut out = vec![];
        for &e in events {
            let (ms, toggled) = match e {
                Down(ms) => (ms, t.down(ms, false)),
                Up(ms) => (ms, t.up(ms, false)),
            };
            if toggled {
                out.push(ms);
            }
        }
        out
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
        assert!(!t.down(0, true));
        assert!(t.up(80, true));
        // and it left no first tap behind
        assert!(!t.down(100, false));
        assert!(!t.up(180, false));
    }

    #[test]
    fn a_long_hold_is_no_tap() {
        let mut t = Tap::default();
        assert!(!t.down(0, true));
        assert!(!t.up(301, true));
        assert!(!t.down(400, false));
        assert!(!t.up(701, false));
        assert!(!t.down(800, false));
        assert!(!t.up(850, false)); // the holds were no first tap: this is one
        assert!(!t.down(1000, true));
        assert!(t.up(1300, true)); // 300 ms still counts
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
            assert_eq!(run(&order).len(), 1);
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
        assert!(!t.up(6050, false));
        assert!(!t.down(9000, false)); // 3 s after the first tap: no pair
        assert!(!t.up(9050, false));
    }
}
