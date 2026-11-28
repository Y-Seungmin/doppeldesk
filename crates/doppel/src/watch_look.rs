//! How `doppel watch` looks: its colours and sizes, where its parts are (`layout`), and the parts themselves
//! drawn on a `Canvas`. Sizes are written as on a 96 DPI screen and turned into pixels with the window's scale
//! (`px`); every place that is returned or taken is in window pixels.

use windows::Win32::Foundation::RECT;

use crate::watch_draw::{Canvas, Font, Pixels, Rgb};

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
    /// The window is tinted with its backdrop: its log and its status line let some of that through.
    pub glass: bool,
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
    Layout { k, head, body, foot, scr, side, room, glass: false }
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
/// whether the settings sheet is open.
pub struct Head<'a> {
    pub name: &'a str,
    pub colour: Rgb,
    pub place: &'a str,
    pub control: bool,
    pub camera: Option<Switch>,
    pub open: bool,
}

/// The header of a session: the agent's name in its colour, where its desktop is, and at the right the button
/// that takes or hands back control (lit while this window has it), the camera's switch and the button of the
/// settings. Returns their places.
pub fn header(c: &Canvas, l: &Layout, head: &Head) -> Header {
    let Head { name, colour, place, control, camera, open } = *head;
    let (k, y) = (l.k, mid(RECT { bottom: l.head.bottom - line(l.k, 1.0) as i32, ..l.head }));
    let more = boxed(l.head.right - px(k, 12.0) - px(k, 32.0), y, px(k, 32.0), px(k, 30.0));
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
        for (at, on, sign, word, lock) in [(first, s.follow, "\u{E8B3}", "따라가기", s.frozen), (second, s.all, "\u{E740}", "전체", false)] {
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
    let label = if control { "조작 중" } else { "조작" };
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

    // The agent: a dot and its name on a tint of its colour.
    let name_w = c.width(name, BODY);
    let chip = boxed(l.head.left + px(k, 14.0), y, px(k, 10.0) + px(k, 8.0) + px(k, 7.0) + name_w + px(k, 10.0), px(k, 28.0));
    let room = button.left - px(k, 10.0);
    if chip.right <= room {
        c.fill_round(chip, px(k, 6.0) as f32, colour, 0.12);
        c.disc(((chip.left + px(k, 14.0)) as f32, y as f32), 4.0 * k, colour, 1.0);
        c.text(row(chip, chip.left + px(k, 25.0), chip.right), name, BODY, mix(colour, WHITE, 0.45), false);
        c.text(row(l.head, chip.right + px(k, 10.0), room), place, BODY, MUT, false);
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

/// What the settings sheet shows: whether the camera follows, the agent's colour, the backdrops and which of
/// them is chosen, and the note under them (in lines).
pub struct Sheet<'a> {
    pub camera: bool,
    pub colour: Rgb,
    pub tiles: [Tile<'a>; 8],
    pub chosen: usize,
    pub note: &'a [String],
}

fn grown(r: RECT, by: i32) -> RECT {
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
    c.text(line(13.0, 17.4, 17.0, 17.0), "보기 설정", Font::text(12.0, 600), MUT, false);
    // The camera: what it does, and its switch.
    c.text(line(42.0, 19.5, 17.0, 67.0), "자동 카메라", BODY, FG, false);
    let small = |c: &Canvas, top: f32, right: f32, said: &str| {
        for (i, words) in wrapped(said, px(k, 340.0 - 17.0 - right), |s| c.width(s, PRINT)).iter().take(2).enumerate() {
            c.text(line(top + PRINT_LINE * i as f32, PRINT_LINE, 17.0, right), words, PRINT, DIM, false);
        }
    };
    small(c, 63.9, 67.0, "동작하는 곳으로 확대해 따라감. 꺼도 휠로 직접 확대 가능");
    let switch = boxed(r.right - px(k, 17.0) - px(k, 40.0), y + px(k, 69.2), px(k, 40.0), px(k, 20.0));
    let knob = |left: f32| ((switch.left + px(k, left)) as f32, mid(switch) as f32);
    if s.camera {
        c.fill_round(switch, 10.0 * k, s.colour, 1.0);
        c.disc(knob(30.0), 6.0 * k, WHITE, 1.0);
    } else {
        c.frame_round(switch, 10.0 * k, self::line(k, 1.0), (0x8a, 0x8a, 0x8f), 1.0);
        c.disc(knob(10.0), 6.0 * k, (0xcf, 0xcf, 0xcf), 1.0);
    }
    c.fill(RECT { bottom: y + px(k, 108.0) + self::line(k, 1.0) as i32, ..line(108.0, 1.0, 13.0, 13.0) }, EDGE, 1.0);
    // The backdrop: what it is, and the eight to choose from.
    c.text(line(120.8, 19.5, 17.0, 17.0), "바탕", BODY, FG, false);
    small(c, 142.45, 17.0, "내 바탕화면은 이 창에서만 그려지고 에이전트 스크린샷엔 안 들어감");
    let round = 6.0 * k;
    for (i, (tile, t)) in at.tiles.into_iter().zip(s.tiles).enumerate() {
        if i == s.chosen {
            // A ring in the agent's colour round the one that is chosen, a little off it.
            c.frame_round(grown(tile, px(k, 4.0)), round + 4.0 * k, 2.0 * k, s.colour, 1.0);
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
        if i == s.chosen {
            let centre = ((tile.right - px(k, 3.0)) as f32, (tile.top + px(k, 3.0)) as f32);
            c.disc(centre, 8.0 * k, s.colour, 1.0);
            let (cx, cy, half) = (centre.0 as i32, centre.1 as i32, px(k, 8.0));
            c.text(RECT { left: cx - half, top: cy - half, right: cx + half, bottom: cy + half }, "\u{E73E}", Font::icon(9.0), WHITE, true);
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
    if !(desk.0 >= 1.0 && desk.1 >= 1.0) {
        return;
    }
    // As large as fits in 168 x 126, the desktop's shape kept.
    let s = (168.0 * k as f64 / desk.0).min(126.0 * k as f64 / desk.1);
    let (w, h) = (((desk.0 * s) as i32).max(1), ((desk.1 * s) as i32).max(1));
    let gap = px(k, 12.0) + line(k, 1.0) as i32;
    let map = RECT { left: at.right - gap - w, top: at.bottom - gap - h, right: at.right - gap, bottom: at.bottom - gap };
    let chip_h = px(k, 22.0);
    if map.left < at.left + gap || map.top - px(k, 9.0) - chip_h < at.top + gap {
        return;
    }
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

/// The line under the header, and the status line: a dot in `colour` and a word for the state in `ink`, what
/// happened last, and at the right end how control is taken.
pub fn chrome(c: &Canvas, l: &Layout, colour: Rgb, ink: Rgb, word: &str, act: &str, hint: &str) {
    let k = l.k;
    let w = line(k, 1.0) as i32;
    c.fill(RECT { top: l.head.bottom - w, ..l.head }, LINE, 1.0);
    c.fill(l.foot, BAR_BG, if l.glass { 0.66 } else { 1.0 });
    c.fill(RECT { bottom: (l.foot.top + w).min(l.foot.bottom), ..l.foot }, LINE, 1.0);
    let text = RECT { top: (l.foot.top + w).min(l.foot.bottom), ..l.foot };
    let (y, mut x) = (mid(text), l.foot.left + px(k, 14.0));
    let right = l.foot.right - px(k, 14.0) - c.width(hint, SMALL);
    c.text(row(text, right, l.foot.right), hint, SMALL, DIM, false);
    c.disc((x as f32 + 4.0 * k, y as f32), 4.0 * k, colour, 1.0);
    x += px(k, 8.0) + px(k, 12.0);
    let room = right - px(k, 12.0);
    c.text(row(text, x, room), word, SMALL, ink, false);
    x += c.width(word, SMALL) + px(k, 12.0);
    c.text(row(text, x, room), act, SMALL, MUT, false);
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
    c.text(done, "다 했음", BODY, WHITE, true);
    let (y, mut x, end) = (mid(at), at.left + px(k, 13.0), done.left - px(k, 10.0));
    c.disc((x as f32 + 4.0 * k, y as f32), 4.0 * k, colour, 1.0);
    x += px(k, 8.0) + px(k, 10.0);
    let said = "에이전트가 부름";
    c.text(row(at, x, end), said, BOLD, FG, false);
    x += c.width(said, BOLD) + px(k, 10.0);
    if x < end {
        c.text(row(at, x, end), reason, BODY, FG, false);
    }
}

/// One thing in the log: a sign for its kind, what was done and to what, and how long ago.
pub struct Row {
    pub sign: char,
    pub what: String,
    pub detail: String,
    pub when: String,
}

/// How high a row of the log is, and where the rows begin under the top of the log.
const ROW: f32 = 50.0;
const ROWS_FROM: f32 = 41.5;
const LOG_FOOT: f32 = 43.0;

/// How many rows of the log show (the last of them may be cut by the line under them).
pub fn rows_shown(l: &Layout) -> usize {
    let room = (l.side.bottom - l.side.top) as f32 - (ROWS_FROM + LOG_FOOT) * l.k;
    if l.side.right <= l.side.left || room <= 0.0 { 0 } else { (room / (ROW * l.k)).ceil() as usize }
}

/// The log at the right of the picture: its name and how many actions there were (`count`), the newest of
/// them first, and `foot` under them.
pub fn side(c: &Canvas, l: &Layout, count: u64, rows: &[Row], foot: &str) {
    let (k, at) = (l.k, l.side);
    if at.right <= at.left {
        return;
    }
    c.clip(at);
    c.fill(at, (0x19, 0x19, 0x1b), if l.glass { 0.7 } else { 1.0 });
    let edge = line(k, 1.0) as i32;
    c.fill(RECT { right: at.left + edge, ..at }, LINE, 1.0);
    let (left, right) = (at.left + edge + px(k, 16.0), at.right - px(k, 16.0));
    let title = RECT { left, top: at.top + px(k, 14.0), right, bottom: at.top + px(k, 33.5) };
    let counted = count.to_string();
    let counted_left = right - c.width(&counted, BODY);
    c.text(row(title, counted_left, right), &counted, BODY, MUT, false);
    c.text(row(title, left, counted_left - px(k, 8.0)), "동작 기록", Font::text(13.0, 600), FG, false);
    let foot_at = RECT { top: (at.bottom - px(k, LOG_FOOT)).max(title.bottom), ..at };
    c.clip(RECT { top: at.top + px(k, ROWS_FROM), bottom: foot_at.top, ..at });
    for (i, r) in rows.iter().enumerate() {
        let top = at.top + px(k, ROWS_FROM + ROW * i as f32);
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
    }
    c.unclip();
    c.fill(RECT { bottom: foot_at.top + edge, ..foot_at }, LINE, 1.0);
    c.text(row(foot_at, left, right), foot, Font::text(12.0, 400), MUT, false);
    c.unclip();
}

/// An agent that may open a session, for the screen that shows while there is none: its name, its colour, and
/// whether doppeldesk is registered with it.
pub struct Known {
    pub name: &'static str,
    pub colour: Rgb,
    pub registered: bool,
}

/// The screen while no session shows: what will appear here, which agents are set up to open one, what to say
/// to them, and `last` (the session that was here before, if any).
pub fn empty(c: &Canvas, l: &Layout, agents: &[Known], last: &str) {
    let k = l.k;
    let w = px(k, 520.0).min((l.body.right - l.body.left - 2 * px(k, 24.0)).max(0));
    let rows = agents.len() as f32;
    let card_h = rows * 37.5 + (rows - 1.0).max(0.0) + 2.0;
    let all = 52.0 + 52.0 + 39.0 + 24.0 + card_h + 40.0 + 41.0 + if last.is_empty() { 0.0 } else { 30.0 };
    let (x, top) = ((l.body.left + l.body.right - w) / 2, (l.body.top + l.body.bottom - px(k, all)) / 2);
    let at = |y: f32, h: f32| RECT { left: x, top: top + px(k, y), right: x + w, bottom: top + px(k, y + h) };
    c.clip(l.body);
    // A badge: a screen.
    let badge = RECT { right: x + px(k, 52.0), ..at(0.0, 52.0) };
    c.fill_round(badge, 13.0 * k, WIN3, 1.0);
    c.text(badge, "\u{E7F4}", Font::icon(22.0), FG, true);
    c.text(at(68.0, 32.0), "에이전트 화면이 여기에 뜸", Font { face: crate::watch_draw::Face::Display, size: 24.0, weight: 600 }, FG, false);
    c.text(at(104.0, 21.0), "아래 에이전트가 doppeldesk 세션을 열면 바로 보이고, 동작마다 포인터가 따라 움직임.", Font::text(14.0, 400), MUT, false);
    let label = Font::text(12.0, 400);
    c.text(at(143.0, 18.0), "연결된 에이전트", label, MUT, false);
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
        let (said, ink) = if agent.registered { ("doppeldesk 등록됨", MUT) } else { ("doppeldesk 등록 안 됨", DIM) };
        let said_left = r.right - px(k, 12.0) - c.width(said, BODY);
        c.text(row(r, said_left, r.right), said, BODY, ink, false);
        if agent.registered {
            c.text(boxed(said_left - px(k, 19.0), y, px(k, 16.0), px(k, 20.0)), "\u{E73E}", Font::icon(13.0), OK, true);
        }
        c.text(row(r, x + px(k, 30.0), said_left - px(k, 24.0)), agent.name, BODY, FG, false);
    }
    let below = 167.0 + card_h;
    c.text(at(below + 16.0, 18.0), "에이전트한테 이렇게 말하면 시작됨", label, MUT, false);
    let prompt = at(below + 40.0, 41.0);
    c.fill_round(prompt, 7.0 * k, (0x15, 0x15, 0x17), 1.0);
    c.frame_round(prompt, 7.0 * k, line(k, 1.0), LINE, 1.0);
    c.text(row(prompt, x + px(k, 13.0), prompt.right - px(k, 13.0)), "doppeldesk로 메모장 열어서 회의록 초안 써 줘", Font::text(14.0, 400), FG, false);
    if !last.is_empty() {
        c.text(at(below + 93.0, 18.0), last, label, DIM, false);
    }
    c.unclip();
}

#[cfg(test)]
mod tests {
    use super::*;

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
