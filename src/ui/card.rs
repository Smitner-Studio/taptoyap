//! The pop-up's card and what it shows: the one drawing of the pop-up, in both styles (the Super
//! minimal capsule and the Full card with its figure), called by the pop-up window and by the
//! settings panel's stage alike. `Card` holds what is on it (the newest words, the timer, the
//! voice wave, the figure's light) and takes the core's events; `render` draws it.

use super::full;
use super::line::{Line, Piece, SPACE, fit_from, slot};
use super::popup::FRAME;
use crate::config::PopupStyle;
use crate::event::Event;
use crate::persona::Persona;
use gpui::{
    AnyElement, FontWeight, RenderImage, SvgRenderer, TextRun, Window, black, div, img, prelude::*,
    px, rgb, rgba,
};
use std::sync::Arc;
use std::time::Instant;

pub const MINIMAL: (f32, f32) = (320.0, 34.0);
pub const FULL: (f32, f32) = (full::WIDTH, full::HEIGHT);
/// Seconds since `last`, which becomes `now`: one frame at most, so after a long sleep the first
/// frame of a fade or a step does not jump.
pub fn frame_dt(last: &mut Instant, now: Instant) -> f32 {
    let dt = now
        .duration_since(*last)
        .as_secs_f32()
        .min(FRAME.as_secs_f32());
    *last = now;
    dt
}

/// The voice wave keeps this many of the recent levels, one every `WAVE_STEP` seconds; a style
/// draws as many of the newest as it has room for.
pub const WAVE: usize = 10;
const WAVE_STEP: f32 = 0.083;
/// The width in pixels of each style's line of words: the card less its padding and what shares
/// the row, at `LINE_SIZE`.
const MINIMAL_LINE: f32 = 181.0;
const FULL_LINE: f32 = 274.0;
const LINE_SIZE: f32 = 13.0;
/// The line's one height, and a word's within it: a word's dotted underline sits at the foot of
/// its box.
const LINE_HEIGHT: f32 = 21.0;
const WORD_HEIGHT: f32 = 16.0;
/// How dim the newest words are, against the text's own colour.
const NEWEST: f32 = 0.6;
/// The dotted underline of an unsure word: the label's grey.
const UNDERLINE: u32 = 0x8d94a5;
/// An alarm's red: the card's edge, and the line's text.
const ALARM_EDGE: u32 = 0xff4d4f;
const ALARM_TEXT: u32 = 0xff8a8c;
/// Where the figure's cell starts, from the card's left edge.
const CELL_LEFT: f32 = 4.0;
/// The meter spans the levels the phrase judge works in: this many dBFS is empty, and
/// `LEVEL_RANGE_DB` above it is full.
const LEVEL_FLOOR_DB: f32 = -50.0;
const LEVEL_RANGE_DB: f32 = 40.0;

/// The size of the card in `style`: one size in every state.
pub fn size(style: PopupStyle) -> (f32, f32) {
    match style {
        PopupStyle::Full => FULL,
        PopupStyle::Minimal => MINIMAL,
    }
}

pub struct Card {
    /// The words, and how each is drawn.
    words: Line,
    /// Said in the words' place while it holds, and whether it is an alarm: the card goes red.
    notice: Option<String>,
    alarm: bool,
    secs: u64,
    /// The loudest level, 0.0 to 1.0, since the wave last took one.
    peak: f32,
    /// The meter's recent levels, the newest last, and the time since the last one was taken.
    wave: [f32; WAVE],
    wave_clock: f32,
    /// The Full card's figure: lit while words arrive, dark between them.
    pub figure: full::Stage,
}

impl Card {
    pub fn new(svg: SvgRenderer) -> Card {
        Card {
            words: Line::default(),
            notice: None,
            alarm: false,
            secs: 0,
            peak: 0.0,
            wave: [0.0; WAVE],
            wave_clock: 0.0,
            figure: full::Stage::new(svg),
        }
    }

    /// A line that stands in for the words (a wait, a failure to paste); `None` brings the words
    /// back. An `alarm` turns the card's edge and the line red. True when what is drawn changed.
    pub fn notice(&mut self, text: Option<String>, alarm: bool) -> bool {
        let alarm = alarm && text.is_some();
        let changed = self.notice != text || self.alarm != alarm;
        self.notice = text;
        self.alarm = alarm;
        self.figure.shocked = alarm;
        changed
    }

    /// A new yap: no words, the timer at zero, the figure back to the silhouette.
    pub fn reset(&mut self) {
        self.notice = None;
        self.alarm = false;
        self.words.clear();
        self.secs = 0;
        self.figure.reset();
    }

    /// The yap is over: the newest words settle to full. True when what is drawn changed.
    pub fn settle(&mut self) -> bool {
        self.words.settle()
    }

    /// Take what the core said about the yap. True when what is drawn changed beyond the wave and
    /// the figure, which the clock moves.
    pub fn event(&mut self, event: &Event, now: Instant) -> bool {
        match event {
            Event::Level(rms) => {
                let db = 20.0 * rms.max(1e-6).log10();
                let level = ((db - LEVEL_FLOOR_DB) / LEVEL_RANGE_DB).clamp(0.0, 1.0);
                self.peak = self.peak.max(level);
                false
            }
            Event::Talking => {
                self.figure.heard(now);
                false
            }
            Event::Elapsed(d) => {
                let changed = self.secs != d.as_secs();
                self.secs = d.as_secs();
                changed
            }
            Event::Words(w) => {
                if self.words.take(&w.sure, &w.tentative) {
                    self.figure.words(now);
                }
                true
            }
            _ => false,
        }
    }

    /// Move the wave, and the figure when `full`, on by `dt` seconds. True when what is drawn
    /// changed.
    pub fn tick(&mut self, now: Instant, dt: f32, full: bool) -> bool {
        let wave = self.bars(WAVE, 11.0);
        self.advance(dt);
        let moved = full && self.figure.step(now, dt);
        moved || wave != self.bars(WAVE, 11.0)
    }

    /// Move the wave on by `dt` seconds: it takes the loudest level of each step.
    fn advance(&mut self, dt: f32) {
        self.wave_clock += dt;
        while self.wave_clock >= WAVE_STEP {
            self.wave_clock -= WAVE_STEP;
            self.wave.rotate_left(1);
            self.wave[WAVE - 1] = std::mem::take(&mut self.peak);
        }
    }

    /// Nothing is left on the wave: no sound is waiting to scroll off.
    pub fn quiet(&self) -> bool {
        self.peak == 0.0 && self.wave.iter().all(|v| *v == 0.0)
    }

    /// The height in pixels of each of the newest `n` wave bars, a flat dot when nothing was
    /// heard and `3 + max` at full scale.
    pub fn bars(&self, n: usize, max: f32) -> Vec<f32> {
        self.wave[WAVE - n..]
            .iter()
            .map(|v| 3.0 + (max * v).round())
            .collect()
    }

    /// The newest words that fit a line `width` pixels wide, each in a slot wide enough for its
    /// bold form, led by an ellipsis if some were cut off at the front.
    fn line(&self, window: &Window, width: f32) -> Vec<(Piece, f32)> {
        let (mut pieces, hidden) = self.words.pieces();
        let font = window.text_style().font();
        let measure = |text: &str, bold: bool| {
            let mut font = font.clone();
            if bold {
                font.weight = FontWeight::BOLD;
            }
            let run = TextRun {
                len: text.len(),
                font,
                color: black(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let shaped = window.text_system().shape_line(
                text.to_string().into(),
                px(LINE_SIZE),
                &[run],
                None,
            );
            f32::from(shaped.width)
        };
        let widths: Vec<f32> = pieces
            .iter()
            .map(|p| slot(measure(&p.text, false), measure(&p.text, true)))
            .collect();
        let (start, elided) = fit_from(&widths, measure("…", false), width, hidden);
        let mut line = Vec::with_capacity(pieces.len() - start + 1);
        if elided {
            let dots = Piece {
                text: "…".into(),
                look: Default::default(),
                newest: false,
            };
            line.push((dots, measure("…", false)));
        }
        line.extend(pieces.drain(start..).zip(widths.into_iter().skip(start)));
        line
    }

    /// The line under the meter: the notice when there is one, else the newest words.
    fn row(&self, window: &Window, width: f32) -> gpui::Div {
        match &self.notice {
            Some(text) => div()
                .min_w(px(0.))
                .h(px(LINE_HEIGHT))
                .line_height(px(LINE_HEIGHT))
                .text_size(px(12.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .when(self.alarm, |d| d.text_color(rgb(ALARM_TEXT)))
                .child(text.clone()),
            None => words(self.line(window, width)),
        }
    }

    /// The card's edge: grey, or red while an alarm stands.
    fn edge(&self) -> gpui::Rgba {
        if self.alarm {
            rgb(ALARM_EDGE)
        } else {
            rgba(0x3a3d4499)
        }
    }

    /// The voice wave: thin grey bars centred on a line, flat dots between words.
    fn meter(&self, n: usize, max: f32) -> impl IntoElement {
        let bars = self
            .bars(n, max)
            .into_iter()
            .map(|h| div().w(px(2.)).h(px(h)).rounded(px(1.)).bg(rgb(0x9aa3b5)));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.))
            .h(px(16.))
            .children(bars)
    }

    fn timer(&self) -> impl IntoElement {
        let timer = format!("{}:{:02}", self.secs / 60, self.secs % 60);
        // Each digit gets a box of its own so the timer never jiggles, whatever the font.
        let digits = timer.chars().map(|c| {
            div()
                .w(px(if c == ':' { 4. } else { 8. }))
                .flex()
                .justify_center()
                .child(c.to_string())
        });
        div().w(px(38.)).flex().flex_row().children(digits)
    }

    /// The card in `style` at `opacity`, `size(style)` big.
    pub fn render(
        &self,
        style: PopupStyle,
        persona: Persona,
        opacity: f32,
        window: &Window,
    ) -> AnyElement {
        match style {
            PopupStyle::Full => self.render_full(persona, opacity, window),
            PopupStyle::Minimal => self.render_minimal(opacity, window),
        }
    }

    fn render_minimal(&self, opacity: f32, window: &Window) -> AnyElement {
        div()
            .size_full()
            .opacity(opacity)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .bg(rgba(0x16171bf2))
            .border_1()
            .border_color(self.edge())
            .rounded(px(MINIMAL.1 / 2.))
            .text_size(px(13.))
            .text_color(rgb(0xd4d6da))
            .child(self.meter(8, 9.0))
            .child(self.timer())
            .child(div().w(px(1.)).h(px(14.)).bg(rgb(0x3a3d44)))
            .child(self.row(window, MINIMAL_LINE).flex_1())
            .into_any_element()
    }

    /// The card: the figure at the left, standing by in the dark and lit while words arrive;
    /// the label, meter and timer on top, the newest words below.
    fn render_full(&self, persona: Persona, opacity: f32, window: &Window) -> AnyElement {
        let label = if self.figure.lit > 0.5 {
            "on the record"
        } else {
            "standing by"
        };
        div()
            .size_full()
            .opacity(opacity)
            .relative()
            .overflow_hidden()
            .bg(rgba(0x16171bf2))
            .border_1()
            .border_color(self.edge())
            .rounded(px(14.))
            .text_size(px(13.))
            .text_color(rgb(0xd4d6da))
            .children(if self.figure.shocked {
                vec![frame(self.figure.shocked_frame(persona), 1.0).into_any_element()]
            } else {
                vec![
                    frame(self.figure.silhouette(persona), 1.0).into_any_element(),
                    frame(self.figure.lit_frame(persona), self.figure.lit).into_any_element(),
                    mouth(self.figure.mouth_sprite(persona), self.figure.lit).into_any_element(),
                ]
            })
            .child(
                div()
                    .absolute()
                    .left(px(80.))
                    .right(px(16.))
                    .top(px(13.))
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.))
                            .h(px(18.))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(rgb(0x8d94a5))
                                    .child(label),
                            )
                            .child(self.meter(WAVE, 11.0))
                            .child(div().flex_1())
                            .child(self.timer()),
                    )
                    .child(self.row(window, FULL_LINE)),
            )
            .into_any_element()
    }
}

/// One line of words that never wraps, never grows the card and keeps one height. Each word has
/// a slot of its own, as wide as its bold form, so a word turning bold or dim moves nothing:
/// the newest words are dimmer, a loud word is bold, an unsure one has a dotted underline.
fn words(pieces: Vec<(Piece, f32)>) -> gpui::Div {
    div()
        .min_w(px(0.))
        .h(px(LINE_HEIGHT))
        .overflow_hidden()
        .whitespace_nowrap()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(SPACE))
        .children(pieces.into_iter().map(|(piece, width)| {
            let mut word = div()
                .w(px(width))
                .h(px(WORD_HEIGHT))
                .line_height(px(WORD_HEIGHT))
                .flex_none()
                .child(piece.text);
            if piece.look.bold {
                word = word.font_weight(FontWeight::BOLD);
            }
            if piece.newest {
                word = word.opacity(NEWEST);
            }
            if piece.look.unsure {
                word = word
                    .border_b_1()
                    .border_dashed()
                    .border_color(rgb(UNDERLINE));
            }
            word
        }))
}

/// The figure's mouth, over the lit frame and fading in with it: the sprite sits at its pose's
/// anchor in the cell (72x68, drawn from the card's left edge at `CELL_LEFT`).
fn mouth(sprite: full::Sprite, opacity: f32) -> impl IntoElement {
    img(sprite.image)
        .absolute()
        .left(px(CELL_LEFT + sprite.left))
        .top(px(sprite.top))
        .w(px(sprite.width))
        .h(px(sprite.height))
        .opacity(opacity)
}

/// A baked frame in the card's left cell (72x68 for the 144x136 file), at `opacity`.
fn frame(image: Arc<RenderImage>, opacity: f32) -> impl IntoElement {
    img(image)
        .absolute()
        .left(px(CELL_LEFT))
        .bottom(px(0.))
        .w(px(72.))
        .h(px(68.))
        .opacity(opacity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::{Word, Words};
    use std::time::Duration;

    fn card() -> Card {
        Card::new(SvgRenderer::new(Arc::new(())))
    }

    fn said(sure: &str, tentative: &str) -> Event {
        let words = |t: &str| t.split_whitespace().map(Word::plain).collect();
        Event::Words(Words {
            sure: words(sure),
            tentative: words(tentative),
        })
    }

    #[test]
    fn the_wave_takes_the_loudest_level_of_each_step_and_flat_dots_stand_by() {
        let now = Instant::now();
        let mut c = card();
        assert_eq!(c.bars(WAVE, 11.0), vec![3.0; WAVE], "flat dots at first");
        for rms in [0.001, 0.3, 0.01] {
            c.event(&Event::Level(rms), now);
        }
        c.advance(WAVE_STEP);
        let newest = *c.bars(WAVE, 11.0).last().unwrap();
        assert!(newest > 3.0, "the step kept the loud one: {newest}");
        c.advance(WAVE_STEP);
        assert_eq!(*c.bars(WAVE, 11.0).last().unwrap(), 3.0, "a quiet step");
    }

    #[test]
    fn words_land_and_a_new_yap_clears_them_and_the_timer_counts_whole_seconds() {
        let now = Instant::now();
        let mut c = card();
        assert!(c.event(&said("Hello", "wor"), now));
        assert!(c.event(&said("world", ""), now));
        assert_eq!(c.words.text(), "Hello world");
        assert!(
            c.event(&Event::Elapsed(Duration::from_millis(1200)), now),
            "the second changed"
        );
        assert!(
            !c.event(&Event::Elapsed(Duration::from_millis(1700)), now),
            "still second one"
        );
        c.reset();
        assert_eq!((c.words.text().as_str(), c.secs), ("", 0));
    }

    #[test]
    fn a_notice_stands_in_for_the_words_until_it_is_cleared_or_a_yap_begins() {
        let mut c = card();
        c.event(&said("Hello", ""), Instant::now());
        assert!(c.notice(Some("Waiting".into()), false));
        assert!(
            !c.notice(Some("Waiting".into()), false),
            "the same line changes nothing"
        );
        assert_eq!(c.notice.as_deref(), Some("Waiting"));
        assert!(c.notice(None, false));
        assert_eq!(c.words.text(), "Hello", "the words were kept under it");
        c.notice(Some("Waiting".into()), false);
        c.reset();
        assert_eq!(c.notice, None);
        assert!(c.notice(Some("Lost".into()), true));
        assert!(c.alarm, "an alarm reddens the card");
        assert!(c.figure.shocked, "and shocks the figure");
        assert!(!c.notice(Some("Lost".into()), true));
        assert!(
            c.notice(Some("Lost".into()), false),
            "the tone is part of what is drawn"
        );
        c.notice(Some("Lost".into()), true);
        c.reset();
        assert!(!c.alarm, "a new yap clears the alarm");
        assert!(!c.figure.shocked, "and the figure's shock");
        assert!(!c.notice(None, true), "an alarm with no words is nothing");
    }

    #[test]
    fn talking_lights_the_figure_and_the_card_has_one_size_per_style() {
        let now = Instant::now();
        let mut c = card();
        c.event(&Event::Talking, now);
        c.figure.step(now, 1.0);
        assert_eq!(c.figure.lit, 1.0);
        assert_eq!(size(PopupStyle::Full), (372.0, 68.0));
        assert_eq!(size(PopupStyle::Minimal), (320.0, 34.0));
    }
}
