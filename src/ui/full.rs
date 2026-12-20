//! The Full pop-up's Glen (or Linda), "standing by": a dark silhouette between words that lights
//! up while words arrive, one of a grid of baked head poses (`src/ui/popup/`) with a mouth sprite
//! drawn on it. Nothing here draws a 3D scene.
//! Motion follows the same rules as the minimal pop-up: a 150 ms fade, no flash, one size, and
//! the mouth moves only on new words. The head follows the pointer: a critically damped spring
//! carries it toward where the pointer is, through the baked poses, and it sways a touch on new
//! words.

use super::popup::FADE;
use crate::persona::{PITCHES, Persona, YAWS};
use gpui::{Image, ImageFormat, RenderImage, SvgRenderer};
use serde::Deserialize;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const WIDTH: f32 = 372.0;
pub const HEIGHT: f32 = 68.0;
/// The figure stays lit this long after the last words, so a breath does not dim him.
const HOLD: Duration = Duration::from_millis(1500);
/// The mouth moves this long after new words, a cycle of four frames at 12 per second.
const TALK: Duration = Duration::from_millis(600);
const MOUTH_FRAME: Duration = Duration::from_millis(83);
/// The head turns all the way (30 degrees) when the pointer is `REACH` pixels to the side of the
/// pop-up's centre, and not at all inside `DEAD_ZONE`, with no jump at its edge.
const DEAD_ZONE: f32 = 60.0;
const REACH: f32 = 600.0;
/// Up and down: the pop-up sits at the foot of the screen, so the way up is long (the head looks
/// all the way up at `REACH_UP` pixels above its centre) and the way down is the strip beneath it.
const DEAD_Y: f32 = 30.0;
const REACH_UP: f32 = 500.0;
const REACH_DOWN: f32 = 70.0;
/// The head's spring: natural frequency in radians per second. Critically damped, so it never
/// overshoots; it covers 95% of the way in about a third of a second.
const SPRING: f32 = 9.0;
/// Closer than this to the target, and slower than this, the spring is at rest.
const SETTLED: f32 = 0.002;
/// A baked pose gives way to the next only this far (in poses) past halfway to it, so a head
/// resting on a boundary never flickers between two.
const HYSTERESIS: f32 = 0.15;
/// New words sway the head by this much of its range, settling in `SWAY_EASE`.
const SWAY: f32 = 0.1;
const SWAY_EASE: f32 = 0.2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouth {
    Closed,
    Half,
    Open,
}

/// Where a pose's mouth goes, in the 144x136 frame's pixels (y down), and how much to scale the
/// front-facing sprite there (sx across, sy up and down).
#[derive(Clone, Copy, Deserialize)]
struct Anchor {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
}

#[derive(Deserialize)]
struct Anchors {
    anchors: Vec<Vec<Anchor>>,
}

/// One figure, decoded: per pose (yaw, pitch) the silhouette and the lit frame, the three mouth
/// sprites, the anchor of each pose's mouth and the shocked frame.
struct Decoded {
    poses: [[[Arc<RenderImage>; 2]; PITCHES]; YAWS],
    mouths: [Arc<RenderImage>; 3],
    anchors: [[Anchor; YAWS]; PITCHES],
    shocked: Arc<RenderImage>,
}

/// A figure is decoded the first time it is wanted and kept for the life of the process, so the
/// pop-up and the settings stage share one copy and a figure nobody picks is never decoded.
static DECODED: [OnceLock<Decoded>; Persona::COUNT] = [const { OnceLock::new() }; Persona::COUNT];

/// A mouth sprite and where it sits in the figure's cell, in the card's pixels.
pub struct Sprite {
    pub image: Arc<RenderImage>,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

pub struct Stage {
    svg: SvgRenderer,
    /// How lit the figure is, 0.0 (silhouette) to 1.0.
    pub lit: f32,
    /// Shocked, both hands up: the whole of what is shown, in the place of the pose and the mouth.
    pub shocked: bool,
    words_at: Option<Instant>,
    /// The last new words or talking, which keeps the figure lit.
    lit_at: Option<Instant>,
    mouth: Mouth,
    /// Where the pointer aims the head, each axis -1.0 to 1.0 (yaw: left to right; pitch: up to
    /// down), where the head is now and how fast it is moving.
    aim: (f32, f32),
    head: (f32, f32),
    speed: (f32, f32),
    /// The baked pose on show (yaw, pitch), which follows the head with some hysteresis.
    pose: (usize, usize),
    /// The sway of the last new words, which settles back to 0.0, and the side of the next one.
    sway: f32,
    sway_left: bool,
}

impl Stage {
    pub fn new(svg: SvgRenderer) -> Stage {
        Stage {
            svg,
            lit: 0.0,
            shocked: false,
            words_at: None,
            lit_at: None,
            mouth: Mouth::Closed,
            aim: (0.0, 0.0),
            head: (0.0, 0.0),
            speed: (0.0, 0.0),
            pose: (YAWS / 2, PITCHES / 2),
            sway: 0.0,
            sway_left: false,
        }
    }

    /// New words arrived.
    pub fn words(&mut self, now: Instant) {
        self.words_at = Some(now);
        self.lit_at = Some(now);
        self.sway = if self.sway_left { -SWAY } else { SWAY };
        self.sway_left = !self.sway_left;
    }

    /// Aim the head: yaw -1.0 at the left to 1.0 at the right, pitch -1.0 up to 1.0 down.
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        self.aim = (yaw.clamp(-1.0, 1.0), pitch.clamp(-1.0, 1.0));
    }

    /// The phrase judge hears the speaker talking: the figure lights, the mouth waits for words.
    pub fn heard(&mut self, now: Instant) {
        self.lit_at = Some(now);
    }

    /// A new yap: back to the silhouette at once, before the window shows.
    pub fn reset(&mut self) {
        self.lit = 0.0;
        self.shocked = false;
        self.words_at = None;
        self.lit_at = None;
        self.mouth = Mouth::Closed;
        self.aim = (0.0, 0.0);
        self.head = (0.0, 0.0);
        self.speed = (0.0, 0.0);
        self.pose = (YAWS / 2, PITCHES / 2);
        self.sway = 0.0;
    }

    /// Whether the figure should be lit now.
    fn talking(&self, now: Instant) -> bool {
        self.lit_at.is_some_and(|t| now.duration_since(t) < HOLD)
    }

    fn mouth_at(&self, now: Instant) -> Mouth {
        let Some(t) = self.words_at else {
            return Mouth::Closed;
        };
        let since = now.duration_since(t);
        if since >= TALK {
            return Mouth::Closed;
        }
        match (since.as_millis() / MOUTH_FRAME.as_millis()) % 4 {
            0 => Mouth::Open,
            2 => Mouth::Closed,
            _ => Mouth::Half,
        }
    }

    /// Move the light, the head and the mouth on by `dt` seconds. True when what is drawn changed:
    /// a head at rest on its pose asks for no frame.
    pub fn step(&mut self, now: Instant, dt: f32) -> bool {
        let target = if self.talking(now) { 1.0 } else { 0.0 };
        let step = dt / FADE;
        let lit = if self.lit < target {
            (self.lit + step).min(target)
        } else {
            (self.lit - step).max(target)
        };
        let mouth = self.mouth_at(now);
        spring(
            &mut self.head.0,
            &mut self.speed.0,
            self.aim.0 + self.sway,
            dt,
        );
        spring(&mut self.head.1, &mut self.speed.1, self.aim.1, dt);
        self.sway *= (-dt / SWAY_EASE).exp();
        if self.sway.abs() < SETTLED {
            self.sway = 0.0;
        }
        let pose = (
            nearest(self.pose.0, self.head.0, YAWS),
            nearest(self.pose.1, self.head.1, PITCHES),
        );
        let changed = lit != self.lit || mouth != self.mouth || pose != self.pose;
        (self.lit, self.mouth, self.pose) = (lit, mouth, pose);
        changed
    }

    /// Decode a figure now, so the first frame drawn finds it: a frame decoded while the card is
    /// showing would let the silhouette flash through.
    pub fn warm(&self, persona: Persona) {
        self.decoded(persona);
    }

    fn decoded(&self, persona: Persona) -> &'static Decoded {
        DECODED[persona.index()].get_or_init(|| {
            let image = |bytes: &[u8]| {
                Image::from_bytes(ImageFormat::Png, bytes.to_vec())
                    .to_image_data(self.svg.clone())
                    .expect("a baked frame decodes")
            };
            let art = persona.art();
            let table: Anchors =
                serde_json::from_str(art.anchors).expect("a baked pose table parses");
            Decoded {
                poses: art.poses.map(|yaw| yaw.map(|pose| pose.map(image))),
                mouths: art.mouths.map(image),
                anchors: std::array::from_fn(|p| std::array::from_fn(|y| table.anchors[p][y])),
                shocked: image(art.shocked),
            }
        })
    }

    fn of(&self, persona: Persona) -> &'static [Arc<RenderImage>; 2] {
        &self.decoded(persona).poses[self.pose.0][self.pose.1]
    }

    pub fn silhouette(&self, persona: Persona) -> Arc<RenderImage> {
        self.of(persona)[0].clone()
    }

    pub fn lit_frame(&self, persona: Persona) -> Arc<RenderImage> {
        self.of(persona)[1].clone()
    }

    /// The shocked frame: the figure lit, both hands up, its mouth open, as one picture.
    pub fn shocked_frame(&self, persona: Persona) -> Arc<RenderImage> {
        self.decoded(persona).shocked.clone()
    }

    /// The mouth as it is now, placed on the lit frame: at the pose's anchor, scaled and squashed
    /// to the turn of the head. The frames are baked at twice the size they show.
    pub fn mouth_sprite(&self, persona: Persona) -> Sprite {
        let d = self.decoded(persona);
        let image = d.mouths[self.mouth as usize].clone();
        let a = d.anchors[self.pose.1][self.pose.0];
        let size = image.size(0);
        let (width, height) = (
            size.width.0 as f32 * a.sx / 2.0,
            size.height.0 as f32 * a.sy / 2.0,
        );
        Sprite {
            image,
            left: a.x / 2.0 - width / 2.0,
            top: a.y / 2.0 - height / 2.0,
            width,
            height,
        }
    }
}

/// One step of a critically damped spring of rate `SPRING` carrying `x` (moving at `v`) toward
/// `target` over `dt` seconds, in closed form so a long frame cannot make it overshoot. At rest
/// it lands exactly on the target.
fn spring(x: &mut f32, v: &mut f32, target: f32, dt: f32) {
    let off = *x - target;
    let carry = *v + SPRING * off;
    let decay = (-SPRING * dt).exp();
    *x = target + (off + carry * dt) * decay;
    *v = (*v - SPRING * carry * dt) * decay;
    if (*x - target).abs() < SETTLED && v.abs() < SETTLED {
        *x = target;
        *v = 0.0;
    }
}

/// The baked pose, of `n` along an axis, nearest to the head's place `head` (-1.0 to 1.0), staying
/// on `current` until the head is `HYSTERESIS` past the halfway point to another.
fn nearest(current: usize, head: f32, n: usize) -> usize {
    let at = (head.clamp(-1.0, 1.0) + 1.0) / 2.0 * (n - 1) as f32;
    if (at - current as f32).abs() > 0.5 + HYSTERESIS {
        at.round() as usize
    } else {
        current
    }
}

/// How far the head turns toward a pointer `dx` pixels right of the pop-up's centre (negative:
/// left): nothing inside the dead zone, then rising to a full turn at `REACH`.
pub fn facing(dx: f32) -> f32 {
    let beyond = (dx.abs() - DEAD_ZONE).max(0.0) / (REACH - DEAD_ZONE);
    dx.signum() * beyond.min(1.0)
}

/// The same up and down, for a pointer `dy` pixels below the pop-up's centre (negative: above):
/// -1.0 is all the way up, 1.0 all the way down.
pub fn facing_y(dy: f32) -> f32 {
    if dy < 0.0 {
        -((-dy - DEAD_Y).max(0.0) / (REACH_UP - DEAD_Y)).min(1.0)
    } else {
        (dy / REACH_DOWN).min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage() -> Stage {
        Stage::new(SvgRenderer::new(Arc::new(())))
    }

    #[test]
    fn every_figure_decodes() {
        // A frame that is not a valid PNG would stop the app the first time it is drawn.
        for p in Persona::all() {
            stage().warm(p);
        }
    }

    #[test]
    fn the_light_holds_after_words_then_fades_out_and_reset_clears_it() {
        let t0 = Instant::now();
        let mut s = stage();
        s.words(t0);
        s.step(t0, 1.0);
        assert_eq!(s.lit, 1.0);
        s.step(t0 + HOLD - Duration::from_millis(1), 1.0);
        assert_eq!(s.lit, 1.0, "still lit just inside the hold");
        s.step(t0 + HOLD, 1.0);
        assert_eq!(s.lit, 0.0, "dark once the hold has passed");
        s.words(t0 + HOLD);
        s.step(t0 + HOLD, 1.0);
        s.reset();
        assert_eq!(s.lit, 0.0);
        assert!(!s.talking(t0 + HOLD));
    }

    #[test]
    fn talking_without_words_lights_the_figure_and_leaves_the_mouth_closed() {
        let t0 = Instant::now();
        let mut s = stage();
        s.heard(t0);
        s.step(t0, 1.0);
        assert_eq!(s.lit, 1.0, "speech lights him");
        assert_eq!(s.mouth_at(t0), Mouth::Closed, "no words, no moving mouth");
        s.step(t0 + HOLD, 1.0);
        assert_eq!(s.lit, 0.0, "quiet dims him");
    }

    #[test]
    fn the_mouth_moves_only_just_after_words() {
        let t0 = Instant::now();
        let mut s = stage();
        assert_eq!(s.mouth_at(t0), Mouth::Closed, "closed before any words");
        s.words(t0);
        assert_eq!(s.mouth_at(t0), Mouth::Open);
        assert_eq!(s.mouth_at(t0 + MOUTH_FRAME), Mouth::Half);
        assert_eq!(s.mouth_at(t0 + MOUTH_FRAME * 2), Mouth::Closed);
        assert_eq!(
            s.mouth_at(t0 + TALK),
            Mouth::Closed,
            "closed after a moment"
        );
    }

    #[test]
    fn step_reports_a_change_only_when_something_changed() {
        let t0 = Instant::now();
        let mut s = stage();
        assert!(!s.step(t0, 0.033), "nothing to draw before words");
        s.words(t0);
        assert!(s.step(t0, 0.033), "the light starts to rise");
        s.step(t0, 1.0);
        let later = t0 + TALK + Duration::from_millis(1);
        s.step(later, 0.033);
        assert!(!s.step(later, 0.033), "lit and mouth closed: unchanged");
    }

    #[test]
    fn the_head_turns_only_beyond_the_dead_zone_and_never_past_full() {
        assert_eq!(facing(0.0), 0.0);
        assert_eq!(
            facing(DEAD_ZONE),
            0.0,
            "still ahead at the edge of the dead zone"
        );
        assert!(facing(DEAD_ZONE + 50.0) > 0.0 && facing(-DEAD_ZONE - 50.0) < 0.0);
        assert_eq!(facing(REACH), 1.0);
        assert_eq!(
            facing(-5.0 * REACH),
            -1.0,
            "a pointer far away turns him no further"
        );
    }

    /// Run the stage for `secs` at 60 frames a second, noting the head's place each frame.
    fn run(s: &mut Stage, secs: f32) -> Vec<f32> {
        let t0 = Instant::now();
        (0..(secs * 60.0) as usize)
            .map(|_| {
                s.step(t0, 1.0 / 60.0);
                s.head.0
            })
            .collect()
    }

    #[test]
    fn the_head_springs_to_the_aim_without_overshoot_and_comes_to_rest_on_it() {
        let mut s = stage();
        s.look(1.0, -1.0);
        let path = run(&mut s, 3.0);
        assert!(
            path.windows(2).all(|w| w[1] >= w[0]),
            "it only ever moves toward the aim"
        );
        assert!(path.iter().all(|x| *x <= 1.0), "no overshoot");
        assert!(path[10] < 0.9, "it eases rather than jumping");
        assert_eq!(
            (s.head, s.speed),
            ((1.0, -1.0), (0.0, 0.0)),
            "at rest on it"
        );
        assert_eq!(
            s.pose,
            (YAWS - 1, 0),
            "the farthest pose, up and to the right"
        );
    }

    #[test]
    fn a_long_frame_cannot_make_the_spring_overshoot() {
        let (mut x, mut v) = (0.0, 0.0);
        spring(&mut x, &mut v, 1.0, 10.0);
        assert!((0.0..=1.0).contains(&x));
        let (mut x, mut v) = (0.0, 5.0);
        spring(&mut x, &mut v, 1.0, 0.0);
        assert_eq!((x, v), (0.0, 5.0), "no time, no change");
    }

    #[test]
    fn a_head_at_rest_asks_for_no_frame_until_the_pointer_moves() {
        let t0 = Instant::now();
        let mut s = stage();
        s.look(0.6, 0.3);
        run(&mut s, 3.0);
        assert!(!s.step(t0, 1.0 / 60.0), "settled: nothing changed");
        assert!(!s.step(t0, 1.0 / 60.0));
        s.look(-0.6, 0.3);
        let asked = (0..120).filter(|_| s.step(t0, 1.0 / 60.0)).count();
        assert!(asked > 0, "it moves again");
        run(&mut s, 3.0);
        assert!(!s.step(t0, 1.0 / 60.0), "and rests again");
    }

    #[test]
    fn the_head_passes_through_every_yaw_pose_in_order_and_never_flickers_back() {
        let mut s = stage();
        s.look(1.0, 0.0);
        let t0 = Instant::now();
        let mut seen = vec![s.pose.0];
        for _ in 0..300 {
            s.step(t0, 1.0 / 60.0);
            if seen.last() != Some(&s.pose.0) {
                seen.push(s.pose.0);
            }
        }
        let all: Vec<usize> = (YAWS / 2..YAWS).collect();
        assert_eq!(
            seen, all,
            "one pose after another, none skipped or repeated"
        );
        s.reset();
        assert_eq!(s.pose, (YAWS / 2, PITCHES / 2));
    }

    #[test]
    fn a_head_resting_on_a_pose_boundary_stays_on_its_pose() {
        // Halfway between poses 4 and 5 of 9, jittering a little either side.
        let half = (4.5 / 8.0) * 2.0 - 1.0;
        let mut at = 4;
        for jitter in [0.0, 0.02, -0.02, 0.03, -0.03, 0.02] {
            at = nearest(at, half + jitter, YAWS);
            assert_eq!(at, 4, "held by the hysteresis");
        }
        assert_eq!(
            nearest(4, half + 0.2, YAWS),
            5,
            "past the margin it moves on"
        );
    }

    #[test]
    fn the_pointer_aims_up_and_down_as_well_as_to_the_sides() {
        assert_eq!(facing_y(0.0), 0.0);
        assert_eq!(facing_y(-DEAD_Y), 0.0, "close above is still level");
        assert!(facing_y(-DEAD_Y - 100.0) < 0.0, "above looks up");
        assert_eq!(facing_y(-REACH_UP), -1.0);
        assert_eq!(
            facing_y(-5.0 * REACH_UP),
            -1.0,
            "no further than all the way up"
        );
        assert!(
            facing_y(30.0) > 0.0 && facing_y(30.0) < 1.0,
            "a little below looks a little down"
        );
        assert_eq!(facing_y(REACH_DOWN), 1.0);
    }

    #[test]
    fn every_pose_has_an_anchor_and_the_mouth_sits_inside_the_frame() {
        for p in Persona::all() {
            let s = stage();
            let d = s.decoded(p);
            for row in &d.anchors {
                for a in row {
                    assert!((0.0..144.0).contains(&a.x) && (0.0..136.0).contains(&a.y));
                    assert!(a.sx > 0.0 && a.sy > 0.0);
                }
            }
        }
    }
}
