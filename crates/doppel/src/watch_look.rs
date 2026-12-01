//! How `doppel watch` looks: its colours and sizes, where its parts are (`layout`), and the parts themselves
//! drawn on a `Canvas`. Sizes are written as on a 96 DPI screen and turned into pixels with the window's scale
//! (`px`); every place that is returned or taken is in window pixels.

use windows::Win32::Foundation::RECT;

use crate::text::W;
use crate::watch_draw::{Canvas, Font, Pixels, Rgb};
use crate::watch_move::OUT;

pub const WIN: Rgb = (0x1c, 0x1c, 0x1e);
pub const WIN2: Rgb = (0x23, 0x23, 0x25);
pub const WIN3: Rgb = (0x2b, 0x2b, 0x2e);
pub const BAR_BG: Rgb = (0x18, 0x18, 0x1a);
pub const LINE: Rgb = (0x2c, 0x2c, 0x2e);
pub const EDGE: Rgb = (0x3a, 0x3a, 0x3e);
pub const FG: Rgb = (0xec, 0xec, 0xea);
pub const MUT: Rgb = (0x9b, 0x9b, 0x96);
pub const DIM: Rgb = (0x6c, 0x6c, 0x68);
pub const AMBER: Rgb = (0xe0, 0xa4, 0x3a);
pub const OK: Rgb = (0x5f, 0xb8, 0x7a);
pub const WHITE: Rgb = (0xff, 0xff, 0xff);
const FLOAT: Rgb = (0x2a, 0x2a, 0x2d);
const LINK: Rgb = (0x9e, 0xc5, 0xff);

pub const BODY: Font = Font::text(13.0, 400);
pub const SMALL: Font = Font::text(12.5, 400);
const BOLD: Font = Font::text(13.0, 700);

/// A length of a 96 DPI screen in this window's pixels.
pub fn px(k: f32, v: f32) -> i32 {
    (v * k).round() as i32
}

/// How wide a line of `v` is drawn: whole pixels, never none.
pub fn line(k: f32, v: f32) -> f32 {
    (v * k).floor().max(1.0)
}

/// `a` with `t` (0 to 1) of `b` mixed in.
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let of = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round().clamp(0.0, 255.0) as u8;
    (of(a.0, b.0), of(a.1, b.1), of(a.2, b.2))
}

/// Where the parts of the window are: the header, the body under it, the status line at the bottom; in the
/// body the picture's part (`scr`) and at its right the log of what the agent did (`side`: as wide as nothing
/// in a narrow window); and in the picture's part the room the picture may take (less the margin round the
/// picture and the line that frames it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub k: f32,
    pub head: RECT,
    pub body: RECT,
    pub foot: RECT,
    pub scr: RECT,
    pub side: RECT,
    pub room: RECT,
    /// How much the window is tinted with its backdrop (0 to 1): its log and its status line let some of
    /// that through.
    pub glass: f32,
}

impl Layout {
    /// The same window with the share `slide` (0 to 1) of the log in it: the log comes in from the right
    /// as wide as it is, and the picture's part has what is left of it.
    pub fn slid(self, slide: f32) -> Layout {
        let wide = self.side.right - self.side.left;
        let out = wide - (wide as f32 * slide.clamp(0.0, 1.0)).round() as i32;
        let side = RECT { left: self.side.left + out, right: self.side.right + out, ..self.side };
        let scr = RECT { right: side.left, ..self.scr };
        let room = RECT { right: (self.room.right + out).max(self.room.left), ..self.room };
        Layout { side, scr, room, ..self }
    }
}

/// Draw `what` as one thing of which `level` shows (0: nothing is drawn, 1: as it is), shifted by `shift`;
/// `bounds` is where it is drawn at most.
pub fn faded(c: &Canvas, bounds: RECT, level: f32, shift: (f32, f32), what: impl FnOnce()) {
    if level <= 0.0 {
        return;
    }
    if level < 1.0 || shift != (0.0, 0.0) {
        c.group(bounds, level, 1.0, (0.0, 0.0), shift);
        what();
        c.ungroup();
    } else {
        what();
    }
}

/// How much of what comes in over `takes` seconds is there, `age` seconds after it began (`after` seconds
/// of that it waits).
fn came(age: f32, after: f32, takes: f32) -> f32 {
    OUT.at(((age - after) / takes).clamp(0.0, 1.0))
}

/// How wide the log is, and how wide the body has to be for it to show.
const SIDE: f32 = 290.0;
const SIDE_FROM: f32 = 760.0;

/// The parts of a window whose client area is `area`, at `k` pixels to one of a 96 DPI screen. A window too
/// low for all of them gives the header what there is, then the status line; no part ever has a negative size.
pub fn layout(area: RECT, k: f32) -> Layout {
    let head = RECT { bottom: (area.top + px(k, 44.0)).min(area.bottom), ..area };
    let foot = RECT { top: (area.bottom - px(k, 34.0)).max(head.bottom), ..area };
    let body = RECT { top: head.bottom, bottom: foot.top, ..area };
    let side = RECT { left: if body.right - body.left >= px(k, SIDE_FROM) { body.right - px(k, SIDE) } else { body.right }, ..body };
    let scr = RECT { right: side.left, ..body };
    let pad = px(k, 15.0);
    let (left, top) = (scr.left + pad, scr.top + pad);
    let room = RECT { left, top, right: (scr.right - pad).max(left), bottom: (scr.bottom - pad).max(top) };
    Layout { k, head, body, foot, scr, side, room, glass: 0.0 }
}

fn mid(r: RECT) -> i32 {
    (r.top + r.bottom) / 2
}

/// `r` as one line of text beginning at `left` and ending at `right` at the latest.
fn row(r: RECT, left: i32, right: i32) -> RECT {
    RECT { left, right: right.max(left), ..r }
}

/// A box `w` x `h` whose left edge is at `left`, centred up and down on `y`.
fn boxed(left: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left, top: y - h / 2, right: left + w, bottom: y - h / 2 + h }
}

/// The header's switch for the camera: which of its two sides is lit, and whether the camera is held still.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Switch {
    pub follow: bool,
    pub all: bool,
    pub frozen: bool,
}

/// What can be pressed in the header, where it was drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Header {
    pub control: RECT,
    pub follow: Option<RECT>,
    pub all: Option<RECT>,
    pub more: RECT,
}

/// The widths of the camera switch's two sides, and of the lock that the first gets while the camera is held.
const SWITCH: (f32, f32, f32) = (82.0, 59.0, 21.0);

/// How wide the camera switch is: set widths, so that what stands left of it has a place that can be told.
pub fn switch_width(k: f32, frozen: bool) -> i32 {
    2 * (line(k, 1.0) as i32 + px(k, 2.0)) + px(k, SWITCH.0 + if frozen { SWITCH.2 } else { 0.0 }) + px(k, 2.0) + px(k, SWITCH.1)
}

/// What the header of a session says: the agent's name and its colour, where its desktop is, whether this
/// window has control, the camera's switch (none: the desktop has no camera, or it is turned off), and
/// whether the settings sheet is open; and for how many seconds the session shows (its header comes in).
pub struct Head<'a> {
    pub name: &'a str,
    pub colour: Rgb,
    pub place: &'a str,
    pub control: bool,
    pub camera: Option<Switch>,
    pub open: bool,
    pub age: f32,
}

/// The header of a session: the agent's name in its colour, where its desktop is, and at the right the button
/// that takes or hands back control (lit while this window has it), the camera's switch and the button of the
/// settings. Returns their places.
pub fn header(c: &Canvas, l: &Layout, head: &Head) -> Header {
    let Head { name, colour, place, control, camera, open, age } = *head;
    let (k, y) = (l.k, mid(RECT { bottom: l.head.bottom - line(l.k, 1.0) as i32, ..l.head }));
    let more = boxed(l.head.right - px(k, 12.0) - px(k, 32.0), y, px(k, 32.0), px(k, 30.0));
    // What stands at the right comes in as one.
    let right_in = came(age, 0.0, 0.2);
    if right_in < 1.0 {
        c.group(l.head, right_in, 1.0, (0.0, 0.0), (0.0, 0.0));
    }
    c.text(more, "\u{E712}", Font::icon(16.0), if open { WHITE } else { (0xcf, 0xcf, 0xcc) }, true);
    let mut right = more.left - px(k, 6.0);
    let (mut follow, mut all) = (None, None);
    if let Some(s) = camera {
        // [ (lock) follow | all ]
        let (edge, pad, gap) = (line(k, 1.0) as i32, px(k, 2.0), px(k, 2.0));
        let outer = boxed(right - switch_width(k, s.frozen), y, switch_width(k, s.frozen), px(k, 30.0));
        c.fill_round(outer, px(k, 7.0) as f32, (0x15, 0x15, 0x17), 1.0);
        c.frame_round(outer, px(k, 7.0) as f32, line(k, 1.0), EDGE, 1.0);
        let inner = RECT { left: outer.left + edge + pad, top: outer.top + edge + pad, right: outer.right - edge - pad, bottom: outer.bottom - edge - pad };
        let first = RECT { right: inner.right - px(k, SWITCH.1) - gap, ..inner };
        let second = RECT { left: first.right + gap, ..inner };
        for (at, on, sign, word, lock) in [(first, s.follow, "\u{E8B3}", W::Follow.s(), s.frozen), (second, s.all, "\u{E740}", W::All.s(), false)] {
            if on {
                c.fill_round(at, px(k, 5.0) as f32, WIN3, 1.0);
            }
            let ink = if on && !s.frozen { FG } else { MUT };
            let mut x = at.left + px(k, 9.0);
            if lock {
                c.text(RECT { left: x, right: x + px(k, 16.0), ..at }, "\u{E72E}", Font::icon(14.0), colour, true);
                x += px(k, SWITCH.2);
            }
            c.text(RECT { left: x, right: x + px(k, 13.0), ..at }, sign, Font::icon(13.0), ink, true);
            c.text(RECT { left: x + px(k, 18.0), ..at }, word, SMALL, ink, false);
        }
        (follow, all) = (Some(first), Some(second));
        right = outer.left - px(k, 6.0);
    }
    // The button, from the right: [keyboard] label [Ctrl+]]
    let label = if control { W::InControl.s() } else { W::Control.s() };
    let (key, key_font) = ("Ctrl+]", Font::text(11.0, 400));
    let key_w = c.width(key, key_font) + px(k, 10.0) + 2;
    let w = px(k, 12.0) + px(k, 16.0) + px(k, 7.0) + c.width(label, BODY) + px(k, 7.0) + key_w + px(k, 12.0) + 2;
    let button = boxed(right - w, y, w, px(k, 30.0));
    let (ground, edge, ink, key_ink, key_edge) = if control { (colour, colour, WHITE, WHITE, (WHITE, 0.67)) } else { (WIN3, EDGE, FG, MUT, ((0x44, 0x44, 0x44), 1.0)) };
    c.fill_round(button, px(k, 6.0) as f32, ground, 1.0);
    c.frame_round(button, px(k, 6.0) as f32, line(k, 1.0), edge, 1.0);
    let mut x = button.left + 1 + px(k, 12.0);
    c.text(boxed(x, y, px(k, 16.0), px(k, 20.0)), "\u{E765}", Font::icon(16.0), ink, true);
    x += px(k, 16.0) + px(k, 7.0);
    c.text(row(button, x, button.right), label, BODY, ink, false);
    x += c.width(label, BODY) + px(k, 7.0);
    let key_box = boxed(x, y, key_w, px(k, 17.0));
    c.frame_round(key_box, px(k, 4.0) as f32, line(k, 1.0), key_edge.0, key_edge.1);
    c.text(key_box, key, key_font, key_ink, true);
    if right_in < 1.0 {
        c.ungroup();
    }

    // The agent: a dot and its name on a tint of its colour. It comes in from a little to the left, and
    // where its desktop is a moment after it.
    let name_w = c.width(name, BODY);
    let chip = boxed(l.head.left + px(k, 14.0), y, px(k, 10.0) + px(k, 8.0) + px(k, 7.0) + name_w + px(k, 10.0), px(k, 28.0));
    let room = button.left - px(k, 10.0);
    if chip.right <= room {
        let (first, second) = (came(age, 0.0, 0.26), came(age, 0.06, 0.26));
        faded(c, l.head, first, (-8.0 * k * (1.0 - first), 0.0), || {
            c.fill_round(chip, px(k, 6.0) as f32, colour, 0.12);
            c.disc(((chip.left + px(k, 14.0)) as f32, y as f32), 4.0 * k, colour, 1.0);
            c.text(row(chip, chip.left + px(k, 25.0), chip.right), name, BODY, mix(colour, WHITE, 0.45), false);
        });
        faded(c, l.head, second, (-8.0 * k * (1.0 - second), 0.0), || c.text(row(l.head, chip.right + px(k, 10.0), room), place, BODY, MUT, false));
    }
    Header { control: button, follow, all, more }
}

/// `s` in lines no wider than `most`, broken only at its spaces (a word wider than that has a line to
/// itself); `wide` says how wide a text is.
pub fn wrapped(s: &str, most: i32, wide: impl Fn(&str) -> i32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in s.split_whitespace() {
        match lines.last_mut() {
            Some(last) if wide(&format!("{last} {word}")) <= most => {
                last.push(' ');
                last.push_str(word);
            }
            _ => lines.push(word.to_string()),
        }
    }
    lines
}

/// The settings sheet that opens under the header's "..." button: where it is, and what can be pressed in it
/// (the row that turns the camera on and off, and the eight backdrops).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SheetAt {
    pub at: RECT,
    pub camera: RECT,
    pub tiles: [RECT; 8],
}

/// The sheet's small print, and how high a line of its note is.
const PRINT: Font = Font::text(11.5, 400);
const PRINT_LINE: f32 = 15.525;
const NOTE_LINE: f32 = 17.25;
/// The most lines the note under the backdrops has.
const NOTE_LINES: usize = 3;

/// The sheet's note in lines.
pub fn note_lines(c: &Canvas, k: f32, note: &str) -> Vec<String> {
    let mut lines = wrapped(note, px(k, 306.0), |s| c.width(s, PRINT));
    lines.truncate(NOTE_LINES);
    lines
}

/// Where the settings sheet is: its right edge under that of the button (`more`), as high as its note of
/// `lines` lines needs; in a window narrower than it, from the window's left edge.
pub fn sheet_rects(head: RECT, more: RECT, k: f32, lines: usize) -> SheetAt {
    let (w, h) = (px(k, 340.0), px(k, 287.5 + NOTE_LINE * lines.clamp(1, NOTE_LINES) as f32 + 15.0));
    let (left, top) = ((more.right - w).max(head.left), more.top + px(k, 36.0));
    let at = RECT { left, top, right: left + w, bottom: top + h };
    let camera = RECT { left: left + px(k, 7.0), top: top + px(k, 34.4), right: at.right - px(k, 7.0), bottom: top + px(k, 104.0) };
    let tile = |i: usize| {
        let (x, y) = (left + px(k, 17.0 + 78.0 * (i % 4) as f32), top + px(k, 181.5 + 51.0 * (i / 4) as f32));
        RECT { left: x, top: y, right: x + px(k, 72.0), bottom: y + px(k, 45.0) }
    };
    SheetAt { at, camera, tiles: std::array::from_fn(tile) }
}

/// One backdrop of the sheet: its picture (`cover`ing the tile) or else its ground, a sign and words in its
/// middle, a label along its bottom; `off`: not to be had (drawn faint).
pub struct Tile<'a> {
    pub picture: Option<Pixels<'a>>,
    pub ground: Rgb,
    pub sign: Option<char>,
    pub words: &'a str,
    pub label: &'a str,
    pub off: bool,
}

/// What the settings sheet shows: how far the switch of the camera is turned on (0: off, 1: on), the
/// agent's colour, the backdrops and which of them is chosen, and the note under them (in lines). What
/// moves in it: how much of the ring and the tick of the chosen one is there (`ring`, 0 to 1), the one that
/// was chosen before and how much of its ring is left (`was`), and a tile that was just pressed with how
/// large it is drawn (`pressed`).
pub struct Sheet<'a> {
    pub camera: f32,
    pub colour: Rgb,
    pub tiles: [Tile<'a>; 8],
    pub chosen: usize,
    pub ring: f32,
    pub was: Option<(usize, f32)>,
    pub pressed: Option<(usize, f32)>,
    pub note: &'a [String],
}

pub fn grown(r: RECT, by: i32) -> RECT {
    RECT { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

/// Draw the settings sheet at `at`. The tiles' pictures are kept in the canvas' places from `slot` on.
pub fn sheet(c: &mut Canvas, k: f32, at: &SheetAt, s: Sheet, slot: usize) {
    let (r, x, y) = (at.at, at.at.left, at.at.top);
    let line = |top: f32, h: f32, left: f32, right: f32| RECT { left: x + px(k, left), top: y + px(k, top), right: r.right - px(k, right), bottom: y + px(k, top + h) };
    c.shadow(r, 10.0 * k, 32.0 * k, px(k, 14.0), 0.7);
    c.fill_round(r, 10.0 * k, FLOAT, 1.0);
    c.frame_round(r, 10.0 * k, self::line(k, 1.0), (0x3c, 0x3c, 0x40), 1.0);
    c.clip(r);
    c.text(line(13.0, 17.4, 17.0, 17.0), W::SheetTitle.s(), Font::text(12.0, 600), MUT, false);
    // The camera: what it does, and its switch.
    c.text(line(42.0, 19.5, 17.0, 67.0), W::AutoCamera.s(), BODY, FG, false);
    let small = |c: &Canvas, top: f32, right: f32, said: &str| {
        for (i, words) in wrapped(said, px(k, 340.0 - 17.0 - right), |s| c.width(s, PRINT)).iter().take(2).enumerate() {
            c.text(line(top + PRINT_LINE * i as f32, PRINT_LINE, 17.0, right), words, PRINT, DIM, false);
        }
    };
    small(c, 63.9, 67.0, W::AutoCameraSaid.s());
    let switch = boxed(r.right - px(k, 17.0) - px(k, 40.0), y + px(k, 69.2), px(k, 40.0), px(k, 20.0));
    // Turned on: filled with the agent's colour, its knob at the right and white.
    let on = s.camera.clamp(0.0, 1.0);
    c.fill_round(switch, 10.0 * k, s.colour, on);
    c.frame_round(switch, 10.0 * k, self::line(k, 1.0), mix((0x8a, 0x8a, 0x8f), s.colour, on), 1.0);
    c.disc((switch.left as f32 + (10.0 + 20.0 * on) * k, mid(switch) as f32), 6.0 * k, mix((0xcf, 0xcf, 0xcf), WHITE, on), 1.0);
    c.fill(RECT { bottom: y + px(k, 108.0) + self::line(k, 1.0) as i32, ..line(108.0, 1.0, 13.0, 13.0) }, EDGE, 1.0);
    // The backdrop: what it is, and the eight to choose from.
    c.text(line(120.8, 19.5, 17.0, 17.0), W::Backdrop.s(), BODY, FG, false);
    small(c, 142.45, 17.0, W::BackdropSaid.s());
    let round = 6.0 * k;
    for (i, (tile, t)) in at.tiles.into_iter().zip(s.tiles).enumerate() {
        // A ring in the agent's colour round the one that is chosen, a little off it (and what is left of
        // the ring of the one before), and a tick at its corner.
        let ring = if i == s.chosen { s.ring } else { s.was.filter(|(was, _)| *was == i).map_or(0.0, |(_, left)| left) }.clamp(0.0, 1.0);
        let pressed = s.pressed.filter(|(p, size)| *p == i && *size < 1.0);
        if let Some((_, size)) = pressed {
            let middle = ((tile.left + tile.right) as f32 / 2.0, (tile.top + tile.bottom) as f32 / 2.0);
            c.group(grown(tile, px(k, 10.0)), 1.0, size, middle, (0.0, 0.0));
        }
        if ring > 0.0 {
            c.frame_round(grown(tile, px(k, 4.0)), round + 4.0 * k, 2.0 * k, s.colour, ring);
        }
        c.fill_round(tile, round, t.ground, 1.0);
        if let Some(p) = t.picture {
            let (w, h) = ((tile.right - tile.left) as f64, (tile.bottom - tile.top) as f64);
            let over = crate::watch_back::cover(p.w as f64, p.h as f64, w, h);
            let over = [tile.left as f32 + over[0] as f32, tile.top as f32 + over[1] as f32, tile.left as f32 + over[2] as f32, tile.top as f32 + over[3] as f32];
            c.picture(slot + i, p, tile, over, round, false);
        }
        c.frame_round(tile, round, self::line(k, 1.0), WHITE, 0.12);
        // In its middle: a sign over lines of words.
        let ink = (0xdd, 0xdd, 0xdd);
        let words: Vec<&str> = t.words.split('\n').filter(|w| !w.is_empty()).collect();
        let sign_h = if t.sign.is_some() { 20.0 } else { 0.0 };
        let mut top = (tile.top + tile.bottom) as f32 / 2.0 - (sign_h + 13.2 * words.len() as f32) * k / 2.0;
        if let Some(sign) = t.sign {
            c.text(RECT { top: top as i32, bottom: (top + 18.0 * k) as i32, ..tile }, &sign.to_string(), Font::icon(15.0), ink, true);
            top += sign_h * k;
        }
        for (n, w) in words.iter().enumerate() {
            let from = top + 13.2 * k * n as f32;
            c.text(RECT { top: from.round() as i32, bottom: (from + 13.2 * k).round() as i32, ..tile }, w, Font::text(11.0, 400), ink, true);
        }
        if !t.label.is_empty() {
            let strip = RECT { top: tile.bottom - px(k, 16.6), ..tile };
            c.clip(strip);
            c.fill_round(tile, round, (0, 0, 0), 0.667);
            c.unclip();
            c.text(strip, t.label, Font::text(10.5, 400), ink, true);
        }
        if t.off {
            c.fill_round(tile, round, FLOAT, 0.65);
        }
        if ring > 0.0 {
            let centre = ((tile.right - px(k, 3.0)) as f32, (tile.top + px(k, 3.0)) as f32);
            let (cx, cy, half) = (centre.0 as i32, centre.1 as i32, px(k, 8.0));
            let tick = RECT { left: cx - half, top: cy - half, right: cx + half, bottom: cy + half };
            // It comes from a little smaller.
            if ring < 1.0 {
                c.group(grown(tick, px(k, 2.0)), ring, 0.6 + 0.4 * ring, centre, (0.0, 0.0));
            }
            c.disc(centre, 8.0 * k, s.colour, 1.0);
            c.text(tick, "\u{E73E}", Font::icon(9.0), WHITE, true);
            if ring < 1.0 {
                c.ungroup();
            }
        }
        if pressed.is_some() {
            c.ungroup();
        }
    }
    for (i, words) in s.note.iter().take(NOTE_LINES).enumerate() {
        c.text(line(287.5 + NOTE_LINE * i as f32, NOTE_LINE, 17.0, 17.0), words, PRINT, DIM, false);
    }
    c.unclip();
}


/// The map of the agent desktop that shows while the picture is zoomed in, at the bottom right of the picture
/// (`at`), and over it how much it is zoomed: the desktop (`desk`, its size) with its windows (left, top,
/// right, bottom) and the part the picture shows (`view`: x, y, w, h). Not drawn where the picture has no room
/// for it.
pub fn minimap(c: &Canvas, k: f32, at: RECT, desk: (f64, f64), view: [f64; 4], windows: &[[i32; 4]], colour: Rgb) {
    let Some((map, s)) = minimap_place(k, at, desk) else { return };
    let chip_h = px(k, 22.0);
    let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
    let place = |r: [f64; 4]| RECT { left: map.left + near(r[0] * s), top: map.top + near(r[1] * s), right: map.left + near(r[2] * s), bottom: map.top + near(r[3] * s) };
    c.fill_round(map, px(k, 6.0) as f32, (0x0d, 0x15, 0x20), 0.8);
    c.clip(map);
    for r in windows {
        c.fill_round(place(r.map(f64::from)), px(k, 2.0) as f32, WHITE, 0.11);
    }
    // What the picture shows stays as it is; the rest of the desktop is darker.
    let v = place([view[0], view[1], view[0] + view[2], view[1] + view[3]]);
    let v = RECT { left: v.left.clamp(map.left, map.right), top: v.top.clamp(map.top, map.bottom), right: v.right.clamp(map.left, map.right), bottom: v.bottom.clamp(map.top, map.bottom) };
    for dark in [RECT { bottom: v.top, ..map }, RECT { top: v.bottom, ..map }, RECT { top: v.top, bottom: v.bottom, right: v.left, ..map }, RECT { top: v.top, bottom: v.bottom, left: v.right, ..map }] {
        c.fill(dark, (0, 0, 0), 0.4);
    }
    c.frame_round(v, px(k, 3.0) as f32, 1.5 * k, colour, 1.0);
    c.unclip();
    c.frame_round(map, px(k, 6.0) as f32, line(k, 1.0), WHITE, 0.165);

    let zoom = format!("{:.1}×", desk.0 / view[2].max(1.0));
    let font = Font::text(11.5, 400);
    let chip_w = c.width(&zoom, font) + 2 * px(k, 8.0) + 2;
    let chip = RECT { left: map.right - chip_w, top: map.top - px(k, 9.0) - chip_h, right: map.right, bottom: map.top - px(k, 9.0) };
    c.fill_round(chip, px(k, 5.0) as f32, (0x1e, 0x1e, 0x20), 0.9);
    c.frame_round(chip, px(k, 5.0) as f32, line(k, 1.0), EDGE, 1.0);
    c.text(chip, &zoom, font, (0xdd, 0xdd, 0xdd), true);
}

/// Where `minimap` draws the map over a picture at `at` of a desktop `desk` large, and its scale: as large as fits
/// in 168 x 126, the desktop's shape kept, in the bottom right corner. None where it and its chip do not fit.
fn minimap_place(k: f32, at: RECT, desk: (f64, f64)) -> Option<(RECT, f64)> {
    if !(desk.0 >= 1.0 && desk.1 >= 1.0) {
        return None;
    }
    let s = (168.0 * k as f64 / desk.0).min(126.0 * k as f64 / desk.1);
    let (w, h) = (((desk.0 * s) as i32).max(1), ((desk.1 * s) as i32).max(1));
    let gap = px(k, 12.0) + line(k, 1.0) as i32;
    let map = RECT { left: at.right - gap - w, top: at.bottom - gap - h, right: at.right - gap, bottom: at.bottom - gap };
    (map.left >= at.left + gap && map.top - px(k, 9.0) - px(k, 22.0) >= at.top + gap).then_some((map, s))
}

/// What the map and the chip above it take of the picture (as wide as the map), for what is to stay clear of
/// them; None where no map is drawn.
pub fn minimap_at(k: f32, at: RECT, desk: (f64, f64)) -> Option<RECT> {
    minimap_place(k, at, desk).map(|(map, _)| RECT { top: map.top - px(k, 9.0) - px(k, 22.0), ..map })
}

/// What the status line says: a dot in `dot` and a word for the state in `ink`, what happened last (`act`), a
/// problem after that (`problem`, with what goes between them), and at the right end how control is taken
/// (`hint`). What moves in it: how much of the word and of what happened shows (`level`: one that is said no
/// more goes, then the next comes), and how far the ring that goes out from the dot while the agent works has
/// gone (`ping`, 0 to 1).
pub struct Status<'a> {
    pub dot: Rgb,
    pub ink: Rgb,
    pub word: &'a str,
    pub act: &'a str,
    pub problem: &'a str,
    pub hint: &'a str,
    pub level: f32,
    pub ping: Option<f32>,
}

/// The line under the header, and the status line.
pub fn chrome(c: &Canvas, l: &Layout, s: &Status) {
    let Status { dot: colour, ink, word, act, problem, hint, level, ping } = *s;
    let k = l.k;
    let w = line(k, 1.0) as i32;
    c.fill(RECT { top: l.head.bottom - w, ..l.head }, LINE, 1.0);
    c.fill(l.foot, BAR_BG, 1.0 - 0.34 * l.glass.clamp(0.0, 1.0));
    c.fill(RECT { bottom: (l.foot.top + w).min(l.foot.bottom), ..l.foot }, LINE, 1.0);
    let text = RECT { top: (l.foot.top + w).min(l.foot.bottom), ..l.foot };
    let (y, x) = (mid(text), l.foot.left + px(k, 14.0));
    let right = l.foot.right - px(k, 14.0) - c.width(hint, SMALL);
    c.text(row(text, right, l.foot.right), hint, SMALL, DIM, false);
    c.disc((x as f32 + 4.0 * k, y as f32), 4.0 * k, colour, 1.0);
    if let Some(gone) = ping {
        // From half as large as the dot's surround to nearly twice, fainter all the way.
        let (far, size) = (OUT.at(gone), 0.5 + 1.3 * OUT.at(gone));
        c.clip(l.foot);
        c.ring((x + px(k, 4.0), y), 7.0 * k * size, 2.0 * k * size, colour, 0.8 * (1.0 - far));
        c.unclip();
    }
    let (x, room) = status_span(c, l, hint);
    let (word_end, start, end) = status_places(c, k, x, room, word, act, problem);
    faded(c, text, level, (0.0, 0.0), || {
        c.text(row(text, x, word_end), word, SMALL, ink, false);
        c.text(row(text, start, end), act, SMALL, MUT, false);
        c.text(row(text, end, room), problem, SMALL, MUT, false);
    });
}

/// Where the status line's words go: from after its dot to before the hint at its right end.
fn status_span(c: &Canvas, l: &Layout, hint: &str) -> (i32, i32) {
    let k = l.k;
    (l.foot.left + px(k, 14.0) + px(k, 8.0) + px(k, 12.0), l.foot.right - px(k, 14.0) - c.width(hint, SMALL) - px(k, 12.0))
}

/// Where the status line's parts go, from `x` to `room`: the word to `word_end`, what happened from `start` to
/// `end`, the problem from there. What the person has to do comes first: the problem is said whole, and the
/// rest gives way to it, cut with an ellipsis: what happened first, all of it, then the word (the dot still
/// says the state), as a call's notice keeps its last words whole.
fn status_places(c: &Canvas, k: f32, x: i32, room: i32, word: &str, act: &str, problem: &str) -> (i32, i32, i32) {
    let (gap, need) = (px(k, 12.0), c.width(problem, SMALL));
    let word_end = (x + c.width(word, SMALL)).min(room - need - gap).max(x);
    let start = word_end + gap;
    (word_end, start, (start + c.width(act, SMALL)).min(room - need).max(start))
}

/// The toast that says a session has opened, in the middle of the window, over the header's lower half:
/// the agent's initial on its colour, its `name` and that it opened its desktop, and under that where the
/// desktop is (`place`).
pub fn toast(c: &Canvas, l: &Layout, name: &str, colour: Rgb, place: &str) {
    let k = l.k;
    let (bold, plain, small) = (Font::text(13.5, 700), Font::text(13.5, 400), Font::text(12.0, 400));
    let said = W::ToastOpened.s();
    let (name_w, said_w) = (c.width(name, bold), c.width(said, plain));
    let words = (name_w + said_w).max(c.width(place, small));
    let w = (px(k, 13.0) + px(k, 26.0) + px(k, 10.0) + words + px(k, 15.0)).min((l.head.right - l.head.left - 2 * px(k, 12.0)).max(0));
    let left = (l.head.left + l.head.right - w) / 2;
    let at = RECT { left, top: l.head.top + px(k, 24.0), right: left + w, bottom: l.head.top + px(k, 24.0 + 60.25) };
    c.shadow(at, 10.0 * k, 32.0 * k, px(k, 12.0), 0.64);
    c.fill_round(at, 10.0 * k, (0x26, 0x26, 0x28), 1.0);
    c.frame_round(at, 10.0 * k, line(k, 1.0), (0x3c, 0x3c, 0x40), 1.0);
    c.clip(at);
    let face = boxed(at.left + px(k, 13.0), mid(at), px(k, 26.0), px(k, 26.0));
    c.fill_round(face, 7.0 * k, colour, 1.0);
    let initial: String = name.chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
    c.text(face, &initial, Font::text(12.0, 700), WHITE, true);
    let (x, end) = (face.right + px(k, 10.0), at.right - px(k, 15.0));
    let first = RECT { left: x, top: at.top + px(k, 11.0), right: end, bottom: at.top + px(k, 31.25) };
    c.text(first, name, bold, FG, false);
    if x + name_w < end {
        c.text(row(first, x + name_w, end), said, plain, FG, false);
    }
    c.text(RECT { top: first.bottom, bottom: at.top + px(k, 49.25), ..first }, place, small, MUT, false);
    c.unclip();
}

/// The line that frames the picture drawn in `pr`: just outside it, `width` wide, its corners round.
pub fn card_edge(c: &Canvas, k: f32, pr: RECT, width: f32, colour: Rgb, a: f32) {
    let w = line(k, width) as i32;
    let r = RECT { left: pr.left - w, top: pr.top - w, right: pr.right + w, bottom: pr.bottom + w };
    c.frame_round(r, CARD_RADIUS * k + w as f32, w as f32, colour, a);
}

/// How round the picture's corners are.
pub const CARD_RADIUS: f32 = 7.0;

/// What a bar that floats over the top of the picture begins with.
pub enum Lead {
    Icon(char),
    /// A turning quarter ring: how far it has turned (0 to 1).
    Spinner(f32),
}

/// A bar that floats over the top of the picture: it begins with `lead`, says `bold` and then `text`, and may
/// end with a `link` (words that are pressed).
pub struct Bar<'a> {
    pub lead: Lead,
    pub bold: &'a str,
    pub text: &'a str,
    pub link: &'a str,
    /// Its ground and its edge.
    pub ground: Rgb,
    pub edge: Rgb,
}

impl Bar<'_> {
    pub const PLAIN: (Rgb, Rgb) = (FLOAT, EDGE);
    pub const WARN: (Rgb, Rgb) = ((0x3a, 0x2f, 0x1a), (0x6b, 0x54, 0x26));
}

fn bar_top(l: &Layout) -> i32 {
    l.scr.top + px(l.k, 24.0)
}

/// Draw `bar` as wide as what it says, in the middle of the picture's part; when that is narrower, the text
/// is cut. Returns the bar's place and its link's (None when there is no link, or no room for it).
pub fn info_bar(c: &Canvas, l: &Layout, bar: &Bar) -> (RECT, Option<RECT>) {
    let k = l.k;
    let (pad, gap, lead_w) = (px(k, 12.0) + 1, px(k, 10.0), px(k, 16.0));
    let wide = |s: &str, font| if s.is_empty() { 0 } else { c.width(s, font) };
    let widths = [wide(bar.bold, BOLD), wide(bar.text, BODY), wide(bar.link, BODY)];
    let parts: i32 = widths.iter().filter(|w| **w > 0).map(|w| w + gap).sum();
    let most = (l.scr.right - l.scr.left - 2 * px(k, 12.0)).max(0);
    let w = (2 * pad + lead_w + parts).min(most);
    let at = RECT { left: (l.scr.left + l.scr.right - w) / 2, top: bar_top(l), right: (l.scr.left + l.scr.right - w) / 2 + w, bottom: bar_top(l) + px(k, 37.0) };
    c.shadow(at, px(k, 7.0) as f32, 14.0 * k, px(k, 5.0), 0.30);
    c.fill_round(at, px(k, 7.0) as f32, bar.ground, 1.0);
    c.frame_round(at, px(k, 7.0) as f32, line(k, 1.0), bar.edge, 1.0);
    let (y, mut x, end) = (mid(at), at.left + pad, at.right - pad);
    match bar.lead {
        Lead::Icon(glyph) => c.text(boxed(x, y, lead_w, px(k, 20.0)), &glyph.to_string(), Font::icon(16.0), FG, true),
        Lead::Spinner(turn) => {
            let (centre, radius) = ((x as f32 + 8.0 * k, y as f32), 6.0 * k);
            c.ring((centre.0 as i32, centre.1 as i32), radius, line(k, 2.0), AMBER, 0.33);
            c.quarter((centre.0.floor(), centre.1.floor()), radius, turn, line(k, 2.0), AMBER, 1.0);
        }
    }
    x += lead_w + gap;
    // The link keeps its place at the end; what is said before it is cut when there is not room for all.
    let link = (widths[2] > 0 && end - widths[2] >= x).then(|| RECT { left: end - widths[2], top: at.top, right: end, bottom: at.bottom });
    let text_end = link.map_or(end, |r| r.left - gap);
    if widths[0] > 0 {
        c.text(row(at, x, text_end), bar.bold, BOLD, FG, false);
        x += widths[0] + gap;
    }
    if widths[1] > 0 && x < text_end {
        c.text(row(at, x, text_end), bar.text, BODY, FG, false);
    }
    if let Some(r) = link {
        c.text(r, bar.link, BODY, LINK, false);
    }
    (at, link)
}

/// The bar that shows while the agent asks for the person, and in it the button that answers "done" without
/// taking control. Both have a place that does not depend on what is asked: the bar a set width (less in a
/// narrow window) in the middle of the picture's part (`Layout::scr`), the button at its right end.
pub fn ask_rects(scr: RECT, k: f32) -> (RECT, RECT) {
    let w = px(k, 560.0).min((scr.right - scr.left - 2 * px(k, 12.0)).max(0));
    let (left, top, h) = ((scr.left + scr.right - w) / 2, scr.top + px(k, 24.0), px(k, 38.0));
    let bar = RECT { left, top, right: left + w, bottom: top + h };
    let (bw, bh) = (px(k, 76.0).min(w), px(k, 26.0));
    let inset = (h - bh) / 2;
    (bar, RECT { left: bar.right - inset - bw, top: top + inset, right: bar.right - inset, bottom: top + inset + bh })
}

/// Draw the bar of `ask_rects`: the agent's colour, that it asks, and for what.
pub fn ask_bar(c: &Canvas, l: &Layout, colour: Rgb, reason: &str) {
    let k = l.k;
    let (at, done) = ask_rects(l.scr, k);
    c.shadow(at, px(k, 7.0) as f32, 14.0 * k, px(k, 5.0), 0.30);
    c.fill_round(at, px(k, 7.0) as f32, mix(FLOAT, colour, 0.16), 1.0);
    c.frame_round(at, px(k, 7.0) as f32, line(k, 1.0), mix(EDGE, colour, 0.55), 1.0);
    c.fill_round(done, px(k, 5.0) as f32, colour, 1.0);
    c.text(done, W::Done.s(), BODY, WHITE, true);
    let (y, mut x, end) = (mid(at), at.left + px(k, 13.0), done.left - px(k, 10.0));
    c.disc((x as f32 + 4.0 * k, y as f32), 4.0 * k, colour, 1.0);
    x += px(k, 8.0) + px(k, 10.0);
    let said = W::AgentAsks.s();
    c.text(row(at, x, end), said, BOLD, FG, false);
    x += c.width(said, BOLD) + px(k, 10.0);
    if x < end {
        c.text(row(at, x, end), reason, BODY, FG, false);
    }
}

/// One thing in the log: a sign for its kind, what was done and to what, and how long ago; and for how many
/// seconds the row is in the log (a new one comes in).
pub struct Row {
    pub sign: char,
    pub what: String,
    pub detail: String,
    pub when: String,
    pub age: f32,
}

/// How high a row of the log is, and where the rows begin under the top of the log.
const ROW: f32 = 50.0;
const ROWS_FROM: f32 = 41.5;
const LOG_FOOT: f32 = 43.0;

/// How long a new row of the log takes to make room for itself, in seconds.
const ROW_GROWS: f32 = 0.26;

/// How many rows of the log are drawn, of rows as old as `ages` says (the newest first, in seconds): those
/// that show, and one more for each that still makes room for itself (at least one). Meanwhile the last
/// ones are still there, going under the line below, where the rows are cut.
pub fn rows_drawn(l: &Layout, ages: impl Iterator<Item = f32>) -> usize {
    rows_shown(l) + ages.take_while(|age| *age < ROW_GROWS).count().max(1)
}

/// How many rows of the log show (the last of them may be cut by the line under them).
pub fn rows_shown(l: &Layout) -> usize {
    let room = (l.side.bottom - l.side.top) as f32 - (ROWS_FROM + LOG_FOOT) * l.k;
    if l.side.right <= l.side.left || room <= 0.0 { 0 } else { (room / (ROW * l.k)).ceil() as usize }
}

/// The log at the right of the picture: its name and how many actions there were (`count`), the newest of
/// them first, and `foot` under them (and how much of that shows). A row that is new makes room for itself
/// (the rows under it go down), comes in from a little above, and is lit in the agent's `colour` for a
/// moment.
pub fn side(c: &Canvas, l: &Layout, colour: Rgb, count: u64, rows: &[Row], foot: (&str, f32)) {
    let (k, at) = (l.k, l.side);
    if at.right <= at.left {
        return;
    }
    c.clip(at);
    c.fill(at, (0x19, 0x19, 0x1b), 1.0 - 0.3 * l.glass.clamp(0.0, 1.0));
    let edge = line(k, 1.0) as i32;
    c.fill(RECT { right: at.left + edge, ..at }, LINE, 1.0);
    let (left, right) = (at.left + edge + px(k, 16.0), at.right - px(k, 16.0));
    let title = RECT { left, top: at.top + px(k, 14.0), right, bottom: at.top + px(k, 33.5) };
    let counted = count.to_string();
    let counted_left = right - c.width(&counted, BODY);
    c.text(row(title, counted_left, right), &counted, BODY, MUT, false);
    c.text(row(title, left, counted_left - px(k, 8.0)), W::LogTitle.s(), Font::text(13.0, 600), FG, false);
    let foot_at = RECT { top: (at.bottom - px(k, LOG_FOOT)).max(title.bottom), ..at };
    c.clip(RECT { top: at.top + px(k, ROWS_FROM), bottom: foot_at.top, ..at });
    // How much the rows above are not yet as high as they will be.
    let mut short = 0.0f32;
    for (i, r) in rows.iter().enumerate() {
        let grown = came(r.age, 0.0, ROW_GROWS);
        let top = at.top + px(k, ROWS_FROM + ROW * i as f32) - short.round() as i32;
        short += ROW * k * (1.0 - grown);
        let whole = RECT { left: at.left + edge, top, right: at.right, bottom: top + px(k, ROW) };
        c.clip(RECT { bottom: top + (ROW * k * grown).round() as i32, ..whole });
        let lit = 1.0 - came(r.age, 0.0, 1.1);
        if lit > 0.0 {
            c.fill(whole, colour, 0.12 * lit);
            c.fill(RECT { right: whole.left + px(k, 2.0), ..whole }, colour, lit);
        }
        let there = came(r.age, 0.0, 0.24);
        if there < 1.0 {
            c.group(whole, there, 1.0, (0.0, 0.0), (0.0, -6.0 * k * (1.0 - grown)));
        }
        let tile = RECT { left, top: top + px(k, 7.0), right: left + px(k, 26.0), bottom: top + px(k, 33.0) };
        c.fill_round(tile, px(k, 6.0) as f32, WIN3, 1.0);
        c.text(tile, &r.sign.to_string(), Font::icon(13.0), FG, true);
        // From the tile's left, not its right: the tile and the gap, each rounded, would be a pixel more.
        let x = left + px(k, 36.0);
        let first = RECT { left: x, top: top + px(k, 7.0), right, bottom: top + px(k, 25.75) };
        c.text(first, &r.what, SMALL, FG, false);
        let said = x + c.width(&r.what, SMALL) + px(k, 4.0);
        if said < right {
            c.text(row(first, said, right), &r.detail, SMALL, MUT, false);
        }
        c.text(RECT { top: first.bottom, bottom: top + px(k, 43.0), ..first }, &r.when, Font::text(11.5, 400), DIM, false);
        if there < 1.0 {
            c.ungroup();
        }
        c.unclip();
    }
    c.unclip();
    c.fill(RECT { bottom: foot_at.top + edge, ..foot_at }, LINE, 1.0);
    faded(c, foot_at, foot.1, (0.0, 0.0), || c.text(row(foot_at, left, right), foot.0, Font::text(12.0, 400), MUT, false));
    c.unclip();
}

/// Where the parts of the screen that waits stand beside a picture: their left edge and their width.
fn waits_parts(l: &Layout) -> (i32, i32) {
    let wide = l.body.right - l.body.left;
    (l.body.left + ((wide as f32 * 0.07) as i32).max(px(l.k, 24.0)), px(l.k, 520.0).min((wide - 2 * px(l.k, 24.0)).max(0)))
}

/// Of the picture behind the screen that waits, the part at its left in which nothing is drawn (Pel begins
/// at 46 in 100 of `pel-empty.png`).
const WAITS_CLEAR: f32 = 0.46;

/// Whether the picture behind the screen that waits (`w` x `h`, drawn as high as the body, at its right) has
/// room beside what the screen says: in a body 900 wide or more, where the picture is whole and what is drawn
/// in it begins right of the screen's parts.
pub fn waits_art(l: &Layout, w: i32, h: i32) -> bool {
    let (wide, high) = ((l.body.right - l.body.left) as f32, (l.body.bottom - l.body.top) as f32);
    let art = high * w as f32 / h.max(1) as f32;
    let (x, parts) = waits_parts(l);
    wide >= px(l.k, 900.0) as f32 && art <= wide && l.body.right as f32 - art * (1.0 - WAITS_CLEAR) >= (x + parts) as f32
}

/// An agent that may open a session, for the screen that shows while there is none: its name, its colour, and
/// whether doppeldesk is registered with it.
pub struct Known {
    pub name: &'static str,
    pub colour: Rgb,
    pub registered: bool,
}

/// The screen while no session shows: what will appear here, which agents are set up to open one, what to say
/// to them, and `last` (the session that was here before, if any). `age`: for how many seconds it shows (its
/// parts come up one after the other; then it is still); none: nothing moves. `art`: a picture is drawn
/// behind it already, at the right (`waits_art`): then its parts stand left of the middle, on that picture.
pub fn empty(c: &Canvas, l: &Layout, agents: &[Known], last: &str, age: Option<f32>, art: bool) {
    let k = l.k;
    // The parts, from the top: each a twentieth of a second after the one before, from a little lower.
    let part = |n: usize, what: &dyn Fn()| {
        let there = age.map_or(1.0, |age| came(age, 0.05 * n as f32, 0.34));
        faded(c, l.body, there, (0.0, 8.0 * k * (1.0 - there)), what);
    };
    let (beside, w) = waits_parts(l);
    let rows = agents.len() as f32;
    let card_h = rows * 37.5 + (rows - 1.0).max(0.0) + 2.0;
    let all = 52.0 + 52.0 + 39.0 + 24.0 + card_h + 40.0 + 41.0 + if last.is_empty() { 0.0 } else { 30.0 };
    let x = if art { beside } else { (l.body.left + l.body.right - w) / 2 };
    let top = (l.body.top + l.body.bottom - px(k, all)) / 2;
    let at = |y: f32, h: f32| RECT { left: x, top: top + px(k, y), right: x + w, bottom: top + px(k, y + h) };
    c.clip(l.body);
    // On the window's own colour, whatever tints the rest of it.
    if !art {
        c.fill(l.body, WIN, 1.0);
    }
    // A badge: a screen.
    let badge = RECT { right: x + px(k, 52.0), ..at(0.0, 52.0) };
    part(0, &|| {
        c.fill_round(badge, 13.0 * k, WIN3, 1.0);
        c.text(badge, "\u{E7F4}", Font::icon(22.0), FG, true);
    });
    part(1, &|| c.text(at(68.0, 32.0), W::EmptyTitle.s(), Font { face: crate::watch_draw::Face::Display, size: 24.0, weight: 600 }, FG, false));
    part(2, &|| c.text(at(104.0, 21.0), W::EmptySaid.s(), Font::text(14.0, 400), MUT, false));
    let label = Font::text(12.0, 400);
    part(3, &|| c.text(at(143.0, 18.0), W::ConnectedAgents.s(), label, MUT, false));
    part(4, &|| {
        let card = at(167.0, card_h);
        c.fill_round(card, 8.0 * k, WIN2, 1.0);
        c.frame_round(card, 8.0 * k, line(k, 1.0), LINE, 1.0);
        for (i, agent) in agents.iter().enumerate() {
            let r = at(168.0 + i as f32 * 38.5, 37.5);
            if i > 0 {
                c.fill(RECT { top: r.top - line(k, 1.0) as i32, bottom: r.top, ..r }, LINE, 1.0);
            }
            let y = mid(r);
            c.disc(((x + px(k, 16.0)) as f32, y as f32), 4.0 * k, agent.colour, 1.0);
            let (said, ink) = if agent.registered { (W::Registered.s(), MUT) } else { (W::NotRegistered.s(), DIM) };
            let said_left = r.right - px(k, 12.0) - c.width(said, BODY);
            c.text(row(r, said_left, r.right), said, BODY, ink, false);
            if agent.registered {
                c.text(boxed(said_left - px(k, 19.0), y, px(k, 16.0), px(k, 20.0)), "\u{E73E}", Font::icon(13.0), OK, true);
            }
            c.text(row(r, x + px(k, 30.0), said_left - px(k, 24.0)), agent.name, BODY, FG, false);
        }
    });
    let below = 167.0 + card_h;
    part(5, &|| {
        c.text(at(below + 16.0, 18.0), W::SayThis.s(), label, MUT, false);
        let prompt = at(below + 40.0, 41.0);
        c.fill_round(prompt, 7.0 * k, (0x15, 0x15, 0x17), 1.0);
        c.frame_round(prompt, 7.0 * k, line(k, 1.0), LINE, 1.0);
        c.text(row(prompt, x + px(k, 13.0), prompt.right - px(k, 13.0)), W::ExamplePrompt.s(), Font::text(14.0, 400), FG, false);
    });
    if !last.is_empty() {
        part(6, &|| c.text(at(below + 93.0, 18.0), last, label, DIM, false));
    }
    c.unclip();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_least_width_a_problem_is_said_whole_and_the_rest_gives_way() {
        use crate::text::Lang;
        let c = Canvas::new().unwrap();
        let l = layout(RECT { left: 0, top: 0, right: crate::watch::LEAST.0 as i32, bottom: crate::watch::LEAST.1 as i32 }, 1.0);
        // Every problem the status line says (watch.rs: problem_text's, and the window's own) after every word for
        // a state, with either hint, in both languages: a problem made longer later fails here.
        let problems = [
            W::ProblemGaveUp, W::ProblemEarlierSession, W::ProblemOtherViewer, W::ProblemControlEnded, W::ProblemNotReleased, W::ProblemStopping, W::ProblemNotInControl,
            W::ProblemExpired, W::ProblemOldHelper, W::ProblemNotGiven, W::ProblemNoAnswer, W::ProblemMayNotHave, W::ProblemTooBig, W::NoScreenToControl, W::BackToWatching,
        ];
        let words = [W::Working, W::Idle, W::Lost, W::TakingOver, W::InControl, W::Asking, W::OtherWindowInControl];
        let mut wrong = Vec::new();
        for lang in [Lang::En, Lang::Ko] {
            let act = format!("{} · 3 s", W::DescClick.in_lang(lang).replace("{target}", "\"Save\""));
            for hint in [W::HintGiveBack, W::HintTake] {
                let (x, room) = status_span(&c, &l, hint.in_lang(lang));
                for word in words.map(|w| w.in_lang(lang)) {
                    for p in problems {
                        let problem = format!(" · ({})", p.in_lang(lang));
                        let (word_end, start, end) = status_places(&c, l.k, x, room, word, &act, &problem);
                        // The problem whole; what was done gives way first, all of it before the word does.
                        let whole = room - end >= c.width(&problem, SMALL);
                        let in_order = word_end == x + c.width(word, SMALL) || end == start;
                        if !whole || !in_order {
                            wrong.push(format!("{lang:?} {word} {p:?}: {} px, the line {}", c.width(&problem, SMALL), room - x));
                        }
                    }
                }
                // What the IME composes, where the picture shows no caret (paint.rs, `status`): its first letter
                // shows, with a problem too.
                for problem in [String::new(), format!(" · ({})", W::ProblemTooBig.in_lang(lang))] {
                    let composing = W::Composing.in_lang(lang).replace("{text}", "가나다라마바사");
                    let (_, start, end) = status_places(&c, l.k, x, room, W::InControl.in_lang(lang), &composing, &problem);
                    // All before its first letter, and that letter.
                    let first = &composing[..composing.find('가').unwrap() + '가'.len_utf8()];
                    if end - start < c.width(first, SMALL) {
                        wrong.push(format!("{lang:?} composing {problem:?}: {} px of {}", end - start, c.width(first, SMALL)));
                    }
                }
                // Where all of it fits, nothing is cut.
                let (word_end, start, end) = status_places(&c, l.k, x, room, "a", "x", " · (y)");
                assert_eq!((word_end - x, end - start), (c.width("a", SMALL), c.width("x", SMALL)));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn the_picture_that_waits_is_drawn_only_where_it_is_whole_beside_the_parts() {
        let of = |w, h| waits_art(&layout(RECT { left: 0, top: 0, right: w, bottom: h }, 1.0), 1536, 1024);
        assert!(of(1160, 688)); // as the window opens
        assert!(!of(899, 500)); // too narrow for both
        assert!(!of(900, 1578)); // higher than wide: the picture would be cut and under the parts
        assert!(!of(1160, 780)); // Pel would begin at 592, the parts end at 601
        assert!(!of(900, 586)); // and here at 489, under the card that ends at 583
        assert!(of(1920, 1080));
    }

    #[test]
    fn the_window_is_a_header_a_body_and_a_status_line() {
        let l = layout(RECT { left: 0, top: 0, right: 1160, bottom: 688 }, 1.0);
        assert_eq!((l.head.top, l.head.bottom), (0, 44));
        assert_eq!((l.body.top, l.body.bottom), (44, 654));
        assert_eq!((l.foot.top, l.foot.bottom), (654, 688));
        // The log is the body's right 290; the picture's part is the rest, and the picture's room that less
        // 14 of margin and the line round the picture.
        assert_eq!((l.side.left, l.side.right, l.scr.left, l.scr.right), (870, 1160, 0, 870));
        assert_eq!((l.room.left, l.room.top, l.room.right, l.room.bottom), (15, 59, 855, 639));
        assert_eq!(rows_shown(&l), 11, "610 high, less 41.5 above the rows and 43 under them, in rows of 50: ten and a part");
        // One more is drawn, and one for each row that still makes room for itself: two that came one after
        // the other push two of the old ones down at once.
        assert_eq!(rows_drawn(&l, [5.0, 9.0].into_iter()), 12);
        assert_eq!(rows_drawn(&l, [0.1, 5.0].into_iter()), 12);
        assert_eq!(rows_drawn(&l, [0.05, 0.1, 5.0, 0.0].into_iter()), 13);
        // A window narrower than 760 has no log: the picture's part is all of the body.
        let narrow = layout(RECT { left: 0, top: 0, right: 759, bottom: 688 }, 1.0);
        assert_eq!((narrow.side.left, narrow.side.right, narrow.scr.right, narrow.room.right), (759, 759, 759, 744));
        assert_eq!(rows_shown(&narrow), 0);
        assert_eq!(layout(RECT { left: 0, top: 0, right: 760, bottom: 688 }, 1.0).scr.right, 470);
        // On a screen at 125 %: every size a quarter bigger, in whole pixels.
        let l = layout(RECT { left: 0, top: 0, right: 1450, bottom: 860 }, 1.25);
        assert_eq!((l.head.bottom, l.foot.top, l.room.left, l.room.top), (55, 817, 19, 74));
        assert_eq!((l.side.left, l.room.right), (1450 - 363, 1450 - 363 - 19));
        // A window with no room: no part is turned inside out, and the room is empty.
        for area in [RECT::default(), RECT { left: 0, top: 0, right: 20, bottom: 30 }, RECT { left: 0, top: 0, right: 400, bottom: 60 }] {
            let l = layout(area, 1.0);
            for r in [l.head, l.body, l.foot, l.scr, l.side, l.room] {
                assert!(r.right >= r.left && r.bottom >= r.top, "{area:?}: {r:?}");
            }
            assert!(l.room.right == l.room.left || l.room.bottom == l.room.top, "{area:?}: {:?}", l.room);
            assert!(l.head.bottom <= area.bottom && l.foot.top >= l.head.bottom);
            assert_eq!(rows_shown(&l), 0);
        }
    }

    #[test]
    fn the_log_slides_in_from_the_right() {
        let l = layout(RECT { left: 0, top: 0, right: 1160, bottom: 688 }, 1.0);
        assert_eq!(l.slid(1.0), l);
        // Not in yet: it lies beside the window, and the picture's part is all of the body.
        let out = l.slid(0.0);
        assert_eq!((out.side.left, out.side.right, out.scr.right, out.room.right), (1160, 1450, 1160, 1145));
        assert_eq!((out.head, out.foot, out.body, out.room.left), (l.head, l.foot, l.body, l.room.left));
        // Half in: as wide as ever, half of it in the window.
        let half = l.slid(0.5);
        assert_eq!((half.side.left, half.side.right, half.scr.right, half.room.right), (1015, 1305, 1015, 1000));
        // More than all, or less than nothing: as all, as nothing.
        assert_eq!((l.slid(7.0), l.slid(-1.0)), (l, out));
        // A window without a log has nothing to slide.
        let narrow = layout(RECT { left: 0, top: 0, right: 700, bottom: 688 }, 1.0);
        assert_eq!(narrow.slid(0.3), narrow);
    }

    #[test]
    fn what_comes_in_waits_and_then_is_there() {
        assert_eq!((came(0.0, 0.0, 0.26), came(0.26, 0.0, 0.26), came(f32::MAX, 0.06, 0.26)), (0.0, 1.0, 1.0));
        assert_eq!(came(0.05, 0.06, 0.26), 0.0, "it waits first");
        let part = came(0.1, 0.06, 0.26);
        assert!(part > 0.0 && part < 1.0, "{part}");
    }

    #[test]
    fn the_done_button_has_its_place_whatever_is_asked() {
        let scr = RECT { left: 0, top: 44, right: 1160, bottom: 654 };
        let (bar, done) = ask_rects(scr, 1.0);
        assert_eq!((bar.left, bar.top, bar.right, bar.bottom), (300, 68, 860, 106));
        assert_eq!((done.left, done.top, done.right, done.bottom), (778, 74, 854, 100));
        // A narrow window: the bar is as wide as there is room, the button still inside it.
        let (bar, done) = ask_rects(RECT { left: 0, top: 44, right: 300, bottom: 400 }, 1.0);
        assert_eq!((bar.left, bar.right), (12, 288));
        assert!(done.left >= bar.left && done.right <= bar.right);
        // No room at all: nothing with a width to press outside the body.
        let (bar, done) = ask_rects(RECT { left: 0, top: 44, right: 10, bottom: 50 }, 1.0);
        assert!(bar.right == bar.left && done.right == done.left, "{bar:?} {done:?}");
    }

    #[test]
    fn the_settings_sheet_hangs_under_its_button() {
        let head = RECT { left: 0, top: 0, right: 1160, bottom: 44 };
        let more = RECT { left: 1116, top: 7, right: 1148, bottom: 37 };
        let s = sheet_rects(head, more, 1.0, 2);
        assert_eq!((s.at.left, s.at.top, s.at.right, s.at.bottom), (808, 43, 1148, 43 + 337));
        assert_eq!((s.camera.left, s.camera.top, s.camera.right, s.camera.bottom), (815, 77, 1141, 147));
        // Two rows of four tiles of 72 x 45, 6 apart, inside the sheet.
        assert_eq!((s.tiles[0].left, s.tiles[0].top, s.tiles[0].right, s.tiles[0].bottom), (825, 225, 897, 270));
        assert_eq!((s.tiles[3].right, s.tiles[4].left, s.tiles[4].top, s.tiles[7].right, s.tiles[7].bottom), (1131, 825, 276, 1131, 321));
        assert!(s.tiles.iter().all(|t| t.left > s.at.left && t.right < s.at.right && t.bottom < s.at.bottom));
        // A note of one line, or of more than three, or of none: the sheet is as high as one to three need.
        assert_eq!(sheet_rects(head, more, 1.0, 1).at.bottom - 43, 320);
        assert_eq!(sheet_rects(head, more, 1.0, 0).at, sheet_rects(head, more, 1.0, 1).at);
        assert_eq!(sheet_rects(head, more, 1.0, 9).at, sheet_rects(head, more, 1.0, 3).at);
        // A window narrower than the sheet: from its left edge, never left of it.
        let narrow = sheet_rects(RECT { left: 0, top: 0, right: 300, bottom: 44 }, RECT { left: 256, top: 7, right: 288, bottom: 37 }, 1.0, 2);
        assert_eq!((narrow.at.left, narrow.at.right), (0, 340));
    }

    #[test]
    fn words_are_wrapped_at_spaces_only() {
        let wide = |s: &str| s.chars().count() as i32;
        assert_eq!(wrapped("가나 다라마 바", 6, wide), ["가나 다라마", "바"]);
        assert_eq!(wrapped("가나 다라마 바", 5, wide), ["가나", "다라마 바"]);
        // A word wider than a line is not cut: it has a line to itself.
        assert_eq!(wrapped("a verylongword b", 4, wide), ["a", "verylongword", "b"]);
        assert_eq!(wrapped("  두   칸  ", 10, wide), ["두 칸"]);
        assert!(wrapped("", 10, wide).is_empty() && wrapped("   ", 10, wide).is_empty());
    }

    #[test]
    fn lines_are_whole_pixels_and_colours_mix() {
        assert_eq!((line(1.0, 1.0), line(1.25, 1.0), line(1.25, 2.0), line(2.0, 1.0), line(0.5, 1.0)), (1.0, 1.0, 2.0, 2.0, 1.0));
        assert_eq!((px(1.25, 44.0), px(1.25, 34.0), px(1.5, 15.0)), (55, 43, 23));
        assert_eq!(mix((0, 0, 0), (200, 100, 50), 0.5), (100, 50, 25));
        assert_eq!(mix((10, 20, 30), (200, 100, 50), 0.0), (10, 20, 30));
    }
}
