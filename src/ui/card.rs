//! The pop-up's card and what it shows: the one drawing of the pop-up, in both styles (the Super
//! minimal capsule and the Full card with its figure), called by the pop-up window and by the
//! settings panel's stage alike. `Card` holds what is on it (the newest words, the timer, and the
//! feel, which moves the bars and the figure) and takes the core's events; `render` draws it.

use super::feel::{self, BAR_ASLEEP, BAR_LIT, Bars, FULL_BARS, Feel, MINIMAL_BARS};
use super::full;
use super::line::{Line, slot};
use super::popup::FRAME;
use super::slide::{Drawn, Measured, Slide};
use crate::config::PopupStyle;
use crate::event::Event;
use gpui::{
    AnyElement, Font, FontWeight, Hsla, StyledText, TextRun, Window, black, div, img, prelude::*,
    px, rgb, rgba,
};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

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

/// No chunk of audio for this long: none comes any more. Longer than the unevenness of a microphone.
const LATE: Duration = Duration::from_millis(100);

/// The width in pixels of each style's line of words: the card less its padding and what shares
/// the row, at `LINE_SIZE`.
const MINIMAL_LINE: f32 = 187.0;
const FULL_LINE: f32 = 274.0;
const LINE_SIZE: f32 = 13.0;
/// The line's one height, and a word's within it: a word's dotted underline sits at the foot of
/// its box.
const LINE_HEIGHT: f32 = 21.0;
const WORD_HEIGHT: f32 = 16.0;
/// How dim the newest words are, against the text's own colour.
const NEWEST: f32 = 0.6;
const TEXT: u32 = 0xd4d6da;
/// The dotted underline of an unsure word.
const UNDERLINE: u32 = 0x8d94a5;
/// An alarm's red: the card's edge, and the line's text.
const ALARM_EDGE: u32 = 0xff4d4f;
const ALARM_TEXT: u32 = 0xff8a8c;
/// The lemon's own words, the yellow of its lit bars. White ones are the person's.
const LEMON: u32 = 0xffd21f;
/// Where the figure's cell starts, from the card's left edge.
const CELL_LEFT: f32 = 4.0;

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
    /// Where they stand, laid out by the next drawing if they changed at that moment: only a window can
    /// measure them.
    slide: RefCell<Slide>,
    unlaid: Cell<Option<Instant>>,
    /// The yap is over: the words stand still.
    over: bool,
    /// Said while they hold, and the words are away. A failure goes before a notice, and the card is red.
    notice: Option<String>,
    failure: Option<String>,
    secs: u64,
    /// What the voice moves, and up to when it has heard.
    feel: Feel,
    heard: Instant,
    /// The person asked for less motion.
    calm: bool,
    /// The bars as last drawn.
    shown: ([u8; feel::BARS], u32),
    /// The Full card's lemon.
    pub figure: full::Stage,
}

impl Card {
    pub fn new() -> Card {
        Card {
            words: Line::default(),
            slide: RefCell::default(),
            unlaid: Cell::default(),
            over: false,
            notice: None,
            failure: None,
            secs: 0,
            feel: Feel::default(),
            heard: Instant::now(),
            calm: super::calm(),
            shown: Default::default(),
            figure: full::Stage::new(),
        }
    }

    /// What the lemon says (nothing heard, a wait, where the words go); `None` brings the words back.
    /// While a failure is told it stays under it. True when what is drawn changed.
    pub fn notice(&mut self, text: Option<String>) -> bool {
        let changed = self.failure.is_none() && self.notice != text;
        self.notice = text;
        changed
    }

    /// What went wrong, which turns the card's edge and the line red. Only another failure, `None` or
    /// a new yap takes it away. True when what is drawn changed.
    pub fn failure(&mut self, text: Option<String>) -> bool {
        let changed = self.failure != text;
        self.figure.shocked = text.is_some();
        self.failure = text;
        changed
    }

    /// What is told in place of the words.
    pub fn says(&self) -> Option<&str> {
        self.failure.as_deref().or(self.notice.as_deref())
    }

    /// What of it stands in the meter's place: a notice, once the yap is over. Before that the meter
    /// shows the person that they are heard, and the notice stands in the words' line.
    fn at_meter(&self) -> Option<&str> {
        let calm = self.over && self.failure.is_none();
        self.notice.as_deref().filter(|_| calm)
    }

    /// What the small card shows alone: beside its meter and timer a sentence has no room.
    fn alone(&self) -> Option<&str> {
        self.failure.as_deref().or(self.at_meter())
    }

    /// What is told, a failure in red.
    fn sentence(&self, text: &str) -> gpui::Div {
        match &self.failure {
            Some(_) => told(text, ALARM_TEXT),
            None => lemon(text),
        }
    }

    /// A new yap: no words, the timer at zero, the lemon asleep again.
    pub fn reset(&mut self) {
        self.notice = None;
        self.failure = None;
        self.words.clear();
        self.slide = RefCell::default();
        self.unlaid = Cell::default();
        self.over = false;
        self.secs = 0;
        self.feel = self.feel.next();
        self.calm = super::calm();
        self.figure.reset();
    }

    /// The yap is over: the newest words settle to full, and all stand. True when what is drawn changed.
    pub fn settle(&mut self) -> bool {
        // What is told leaves the words' line for the meter's place.
        let told = !std::mem::replace(&mut self.over, true) && self.notice.is_some();
        let moved = self.slide.get_mut().moves();
        self.slide.get_mut().land();
        let dim = self.words.settle();
        if dim {
            self.unlaid.set(Some(Instant::now()));
        }
        dim || moved || told
    }

    /// Take what the core said about the yap. True when what is drawn changed beyond the bars and
    /// the figure, which `tick` draws.
    pub fn event(&mut self, event: &Event, now: Instant) -> bool {
        match event {
            Event::Level(rms) => {
                self.feel.hear(Some(*rms));
                self.heard = now;
                false
            }
            Event::Elapsed(d) => {
                let changed = self.secs != d.as_secs();
                self.secs = d.as_secs();
                changed
            }
            Event::Words(w) => {
                self.words.take(&w.sure, &w.tentative);
                self.unlaid.set(Some(now));
                true
            }
            _ => false,
        }
    }

    /// Move the words and, when `full`, the figure on by `dt` seconds, and the feel to its rest once no sound
    /// comes.
    /// True when what is drawn changed since the last tick.
    pub fn tick(&mut self, now: Instant, dt: f32, full: bool) -> bool {
        let chunk = Duration::from_secs_f64(feel::CHUNK);
        while !self.feel.still() && now.duration_since(self.heard) >= LATE {
            self.feel.hear(None);
            self.heard += chunk;
        }
        let bars = self.look();
        let mut moved = std::mem::replace(&mut self.shown, bars) != bars;
        moved |= self.slide.get_mut().step(dt);
        let face = self.feel.face(self.calm);
        full && self.figure.step(now, dt, face) || moved
    }

    /// Something still moves on its own, the figure too when it is shown (`full`).
    pub fn moves(&self, full: bool) -> bool {
        // A window nobody can see is not drawn, so the wait for its drawing ends.
        let laid = |at: Instant| at.elapsed() < Duration::from_secs(1);
        !self.feel.still()
            || full && self.figure.behind()
            || self.slide.borrow().moves()
            || self.unlaid.get().is_some_and(laid)
    }

    /// The bars as they are drawn: the height of each in half pixels over the lowest, in the Full card,
    /// and their colour. What differs by less looks the same.
    fn look(&self) -> ([u8; feel::BARS], u32) {
        let span = 2.0 * (FULL_BARS.high - FULL_BARS.low);
        let heights = self.feel.bars().map(|bar| (bar * span).round() as u8);
        (heights, self.colour())
    }

    fn colour(&self) -> u32 {
        let lit = self.feel.face(true).lit;
        let part = |i: usize| (BAR_ASLEEP[i] + (BAR_LIT[i] - BAR_ASLEEP[i]) * lit).round() as u32;
        part(0) << 16 | part(1) << 8 | part(2)
    }

    /// Give the words that changed their places on a line `width` pixels wide, the part `free` of it free.
    fn lay(&self, window: &Window, width: f32, free: f64) {
        let mut slide = self.slide.borrow_mut();
        slide.aim(width, free, self.calm);
        if self.unlaid.take().is_none() {
            return;
        }
        let shaped = |text: &str, bold: bool| {
            let run = run(text.len(), bold, window, black());
            window
                .text_system()
                .shape_line(text.to_string().into(), px(LINE_SIZE), &[run], None)
        };
        let (pieces, from) = self.words.pieces();
        let words = pieces.into_iter().map(|piece| {
            let (plain, bold) = (shaped(&piece.text, false), shaped(&piece.text, true));
            let own = if piece.look.bold { &bold } else { &plain };
            let ends = piece.text.char_indices().map(|(i, _)| i);
            let ends = ends.chain([piece.text.len()]);
            Measured {
                stops: ends.map(|i| f32::from(own.x_for_index(i))).collect(),
                width: slot(f32::from(plain.width), f32::from(bold.width)),
                piece,
            }
        });
        slide.lay(from, words.collect());
        if self.over {
            slide.land();
        }
    }

    /// The words on one line that never wraps, never grows the card and keeps one height. Each word has a
    /// slot of its own, as wide as its bold form, so a word turning bold or dim moves nothing: the newest
    /// words are dimmer, a loud word is bold, an unsure one has a dotted underline.
    fn line(&self, window: &Window, width: f32) -> gpui::Div {
        let slide = self.slide.borrow();
        div()
            .relative()
            .w(px(width))
            .h(px(LINE_HEIGHT))
            .overflow_hidden()
            .whitespace_nowrap()
            .children(slide.drawn().map(|word| drawn(&slide, word, window)))
    }

    /// The line of the words: empty while the lemon speaks at the meter, and what is told otherwise goes
    /// before them.
    fn row(&self, window: &Window, width: f32, free: f64) -> gpui::Div {
        self.lay(window, width, free);
        match self.says() {
            Some(_) if self.at_meter().is_some() => div().h(px(LINE_HEIGHT)),
            Some(text) => self.sentence(text),
            None => self.line(window, width),
        }
    }

    /// The card's edge: grey, or red while a failure stands.
    fn edge(&self) -> gpui::Rgba {
        if self.failure.is_some() {
            rgb(ALARM_EDGE)
        } else {
            rgba(0x3a3d4499)
        }
    }

    /// The voice: yellow bars centred on a line, dots while it is quiet.
    fn meter(&self, style: &Bars) -> impl IntoElement {
        let colour = rgb(self.colour());
        let bars = self.feel.bars().map(|bar| {
            div()
                .w(px(style.wide))
                .h(px(style.low + (style.high - style.low) * bar))
                .rounded(px(style.wide / 2.))
                .bg(colour)
        });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(style.gap))
            .h_full()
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
    pub fn render(&self, style: PopupStyle, opacity: f32, window: &Window) -> AnyElement {
        match style {
            PopupStyle::Full => self.render_full(opacity, window),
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
            .font_family(font(window).family)
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .map(|card| match self.alone() {
                Some(text) => card.child(self.sentence(text).flex_1()),
                None => card
                    .child(self.meter(&MINIMAL_BARS))
                    .child(self.timer())
                    .child(div().w(px(1.)).h(px(14.)).bg(rgb(0x3a3d44)))
                    .child(self.row(window, MINIMAL_LINE, feel::MINIMAL_FREE).flex_1()),
            })
            .into_any_element()
    }

    /// The card: the figure at the left, dark while it sleeps and lit while it hears somebody; the
    /// meter and the timer on top, the newest words below.
    fn render_full(&self, opacity: f32, window: &Window) -> AnyElement {
        div()
            .size_full()
            .opacity(opacity)
            .relative()
            .overflow_hidden()
            .bg(rgba(0x16171bf2))
            .border_1()
            .border_color(self.edge())
            .rounded(px(14.))
            .font_family(font(window).family)
            .text_size(px(13.))
            .text_color(rgb(TEXT))
            .children(self.figure.picture(window.scale_factor()).map(|picture| {
                img(picture)
                    .absolute()
                    .left(px(CELL_LEFT))
                    .bottom(px(0.))
                    .w(px(full::CELL.0))
                    .h(px(full::CELL.1))
            }))
            .child(
                div()
                    .absolute()
                    .left(px(80.))
                    .right(px(16.))
                    .top(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .h(px(22.))
                            .map(|top| match self.at_meter() {
                                Some(text) => top.child(lemon(text).flex_1().mr(px(8.))),
                                None => top.child(self.meter(&FULL_BARS)),
                            })
                            // On the line it has beside the bars' middle, a pixel lower.
                            .child(div().pt(px(2.)).child(self.timer())),
                    )
                    .child(self.row(window, FULL_LINE, feel::FREE)),
            )
            .into_any_element()
    }
}

/// A sentence of the app's own, on one line that ends in dots where the room does.
fn told(text: &str, colour: u32) -> gpui::Div {
    div()
        .min_w(px(0.))
        .h(px(LINE_HEIGHT))
        .line_height(px(LINE_HEIGHT))
        .text_size(px(12.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_color(rgb(colour))
        .child(text.to_string())
}

/// What the lemon says, a step heavier than the person's words: in thin letters its yellow is paler than the
/// lemon beside it.
fn lemon(text: &str) -> gpui::Div {
    told(text, LEMON).font_weight(FontWeight::SEMIBOLD)
}

/// The window's font by the name of a family that is installed. Most Linux desks lack the system font GPUI
/// asks for; by that font's name it hands out another family's regular face there, whatever the weight.
fn font(window: &Window) -> Font {
    let mut font = window.text_style().font();
    let text = window.text_system();
    if let Some(found) = text.get_font_for_id(text.resolve_font(&font)) {
        font.family = found.family;
    }
    font
}

fn run(len: usize, bold: bool, window: &Window, color: Hsla) -> TextRun {
    let mut font = font(window);
    if bold {
        font.weight = FontWeight::BOLD;
    }
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// One word on the line. At the left edge each of its letters has as much colour as its place leaves it.
fn drawn(
    slide: &Slide,
    Drawn {
        word,
        left,
        opacity,
    }: Drawn,
    window: &Window,
) -> gpui::Div {
    let (text, look) = (&word.piece.text, word.piece.look);
    let colour = |x: f32| Hsla::from(rgb(TEXT)).opacity(slide.edge(x));
    let runs = if slide.edge(left) == 1.0 {
        vec![run(text.len(), look.bold, window, colour(left))]
    } else {
        let letters = text.chars().zip(word.stops.windows(2));
        let letter = |(c, stop): (char, &[f32])| {
            let middle = left + (stop[0] + stop[1]) / 2.0;
            run(c.len_utf8(), look.bold, window, colour(middle))
        };
        letters.map(letter).collect()
    };
    let dim = if word.piece.newest { NEWEST } else { 1.0 };
    let edge = slide.edge(left + word.width / 2.0);
    div()
        .absolute()
        .top(px((LINE_HEIGHT - WORD_HEIGHT) / 2.))
        .left(px(left))
        .w(px(word.width))
        .h(px(WORD_HEIGHT))
        .line_height(px(WORD_HEIGHT))
        .opacity(opacity * dim)
        .when(look.unsure, |d| {
            d.border_b_1()
                .border_dashed()
                .border_color(Hsla::from(rgb(UNDERLINE)).opacity(edge))
        })
        .child(StyledText::new(text.clone()).with_runs(runs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcribe::{Word, Words};
    use std::time::Duration;

    fn card() -> Card {
        Card::new()
    }

    fn said(sure: &str, tentative: &str) -> Event {
        let words = |t: &str| t.split_whitespace().map(Word::plain).collect();
        Event::Words(Words {
            sure: words(sure),
            tentative: words(tentative),
        })
    }

    #[test]
    fn the_bars_and_the_lemon_wake_with_a_sound_and_rest_when_none_comes() {
        let mut now = Instant::now();
        let mut c = card();
        c.figure.draw();
        c.tick(now, 0.016, true);
        assert!(!c.tick(now, 0.016, true) && !c.moves(true), "nothing moves");
        let asleep = c.look();
        assert_eq!(asleep, ([0; feel::BARS], 0x6b560e));
        for rms in [0.0001, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05] {
            c.event(&Event::Level(rms), now);
            now += Duration::from_millis(20);
        }
        assert!(c.tick(now, 0.016, true) && c.moves(true));
        let (heights, colour) = c.look();
        assert!(heights[feel::BARS / 2] > 10, "{heights:?}");
        assert_eq!(colour, 0xffd21f);
        now += Duration::from_secs(4);
        assert!(c.tick(now, 0.033, true));
        assert_eq!((c.look(), c.moves(true)), (asleep, false));
        assert!(
            !c.tick(now + feel::FRAME, 0.016, true),
            "at rest nothing is drawn"
        );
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
    fn new_words_keep_the_card_moving_until_they_are_drawn_but_not_for_a_window_nobody_sees() {
        let mut c = card();
        c.event(&said("Hello", ""), Instant::now());
        assert!(c.moves(false));
        c.event(&said("world", ""), Instant::now() - Duration::from_secs(2));
        assert!(!c.moves(false));
    }

    #[test]
    fn a_notice_stands_in_for_the_words_until_it_is_cleared_or_a_yap_begins() {
        let mut c = card();
        c.event(&said("Hello", ""), Instant::now());
        assert!(c.notice(Some("Waiting".into())));
        assert!(
            !c.notice(Some("Waiting".into())),
            "the same line changes nothing"
        );
        assert_eq!(c.says(), Some("Waiting"));
        assert!(c.notice(None));
        assert_eq!(c.words.text(), "Hello", "the words were kept under it");
        c.notice(Some("Waiting".into()));
        c.reset();
        assert_eq!(c.says(), None);
    }

    #[test]
    fn a_notice_takes_the_meters_place_once_the_yap_is_over_and_a_failure_never_does() {
        let mut c = card();
        c.notice(Some("Voice goes to box.lan".into()));
        assert_eq!(c.at_meter(), None, "the meter shows that they are heard");
        assert_eq!(c.alone(), None);
        assert!(c.settle(), "it moves there");
        assert_eq!(c.at_meter(), Some("Voice goes to box.lan"));
        c.failure(Some("Silent".into()));
        assert_eq!((c.at_meter(), c.says()), (None, Some("Silent")));
        assert_eq!(c.alone(), Some("Silent"), "the small card's row is its own");
        c.failure(None);
        assert_eq!(c.at_meter(), Some("Voice goes to box.lan"));
        c.reset();
        assert_eq!(c.at_meter(), None);
    }

    #[test]
    fn a_failure_gives_way_to_another_failure_and_to_a_new_yap_and_to_nothing_less() {
        let mut c = card();
        assert!(c.failure(Some("Silent".into())));
        assert!(c.figure.shocked, "it shocks the figure");
        assert!(!c.failure(Some("Silent".into())));
        assert!(!c.notice(Some("Waiting".into())), "nothing is drawn anew");
        assert_eq!(c.says(), Some("Silent"));
        assert!(c.failure(Some("Lost".into())));
        assert_eq!(c.says(), Some("Lost"));
        assert!(!c.notice(None));
        assert_eq!(c.says(), Some("Lost"));
        // Its time is over: what came meanwhile and still holds is told.
        c.notice(Some("Waiting".into()));
        assert!(c.failure(None));
        assert_eq!(c.says(), Some("Waiting"));
        assert!(!c.figure.shocked);
        c.failure(Some("Lost".into()));
        c.reset();
        assert_eq!(c.says(), None);
        assert!(!c.figure.shocked);
    }

    #[test]
    fn the_card_has_one_size_per_style() {
        assert_eq!(size(PopupStyle::Full), (372.0, 68.0));
        assert_eq!(size(PopupStyle::Minimal), (320.0, 34.0));
    }
}
