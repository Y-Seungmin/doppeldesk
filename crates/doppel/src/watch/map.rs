//! Where things are: the agent desktop's picture in the window and a press on it as a point of the agent desktop,
//! and the buttons drawn (the header's, the settings sheet's, a minimized window's chip) that a press is judged by.

use super::*;

/// A minimized window's button as it was drawn.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chip {
    pub(super) at: RECT,
    pub(super) hwnd: u64,
    pub(super) title: String,
    /// Whose window it was told as (`Minimized`): sent back with the press.
    pub(super) owner: (u32, u64),
}

/// The buttons on screen: what the last paint drew, for which session, and whether a press on one acts (drawn
/// bright: this window's control was confirmed by the guest). A press is judged by these and nothing else: the
/// list may have changed since, and the person pressed what they saw.
#[derive(Default)]
pub(super) struct Chips {
    pub(super) session: u64,
    pub(super) live: bool,
    pub(super) list: Vec<Chip>,
}

/// The buttons for the minimized windows `told`, in `chip_rects` (what the agent desktop says is not trusted
/// to be few or short).
pub(super) fn chips(room: RECT, k: f32, told: &[doppel_proto::Minimized]) -> Vec<Chip> {
    let rects = chip_rects(room, k, told.len().min(doppel_proto::MINIMIZED_MAX));
    let cut = |t: &str| -> String { t.chars().take(doppel_proto::MINIMIZED_TITLE).collect() };
    rects.into_iter().zip(told).map(|(at, m)| Chip { at, hwnd: m.hwnd, title: cut(&m.title), owner: (m.pid, m.began) }).collect()
}

/// What a press at (x, y) is to the buttons drawn. None: on none of them. Some(None): on one that does nothing
/// now (drawn dim, drawn for another session than the one on screen, or this window is not in control any
/// more). Some(Some(button)): bring that window back.
pub(super) fn chip_pressed(drawn: &Chips, session: u64, in_control: bool, x: i32, y: i32) -> Option<Option<&Chip>> {
    let chip = drawn.list.iter().find(|c| x >= c.at.left && x < c.at.right && y >= c.at.top && y < c.at.bottom)?;
    Some((drawn.live && in_control && drawn.session == session).then_some(chip))
}

/// The buttons for `n` minimized windows: a row along the bottom of the picture's room (`Layout::room`, at `k`
/// pixels to one of a 96 DPI screen), from its left, as many as fit.
fn chip_rects(room: RECT, k: f32, n: usize) -> Vec<RECT> {
    let (w, h, gap) = (px(k, 200.0), px(k, 28.0), px(k, 6.0));
    let bottom = room.bottom - gap;
    (0..n as i32)
        .map(|i| RECT { left: room.left + gap + i * (w + gap), top: bottom - h, right: room.left + gap + i * (w + gap) + w, bottom })
        .take_while(|r| r.right <= room.right && r.top >= room.top)
        .collect()
}

/// What can be pressed beside the picture and the minimized windows' buttons, as the last paint drew it, and
/// the session it was drawn for. A press is judged by these and nothing else: the person pressed what they saw.
#[derive(Default)]
pub(super) struct Buttons {
    pub(super) session: u64,
    /// The header's button: take control, or hand it back.
    pub(super) control: Option<RECT>,
    /// The header's switch for the camera: follow the agent, or show all of the desktop.
    pub(super) follow: Option<RECT>,
    pub(super) all: Option<RECT>,
    /// The header's button of the settings, and their sheet while it is open.
    pub(super) more: Option<RECT>,
    pub(super) sheet: Option<look::SheetAt>,
    /// Whether this window's control was confirmed when they were drawn (the header's button said so): then
    /// the button hands back, otherwise it takes control. While control is asked for and not yet confirmed
    /// it still says "take", and a press on it is nothing more to do (Ctrl+] gives the asking up).
    pub(super) held: bool,
    /// "Back to watching" in the bar over the top of the picture that says where input goes. The bar itself is
    /// no button: a press on it is on the picture under it.
    pub(super) back: Option<RECT>,
    /// "Done" (hands back without taking control), and the request of the agent it was drawn for.
    pub(super) done: Option<(RECT, doppel_proto::Hold)>,
}

/// What a press on one of the `Buttons` asks for.
#[derive(Debug, PartialEq)]
pub(super) enum Pressed {
    /// Take control (true) or hand it back, as the button said when it was drawn: pressed after that has
    /// changed (Ctrl+] came between the paint and the press) it does nothing, and never the opposite.
    Control(bool),
    /// The agent's request (the one the button was drawn for) is done.
    Done(doppel_proto::Hold),
    /// The camera follows the agent (true), or shows all of the desktop.
    Follow(bool),
    /// Open the settings sheet, or close it.
    More,
    /// In the settings sheet: turn the camera's following on or off, choose the backdrop of a tile, or
    /// nothing (the sheet itself).
    Camera,
    Tile(usize),
    Sheet,
    /// Nothing: a button drawn for another session than the one on screen now.
    Nothing,
}

/// Whether a press on a button that was drawn to take control (`take`) or to hand it back turns the control
/// now (`on`: this window has it or asks for it; `acked`: it is confirmed): "take" only while this window only
/// watches, "hand back" only while its control is confirmed. So a button drawn before Ctrl+] came (once or
/// twice) never does the opposite of what it said, and never gives up a control that is only asked for.
pub(super) fn control_pressed(take: bool, on: bool, acked: bool) -> bool {
    if take { !on } else { on && acked }
}

/// What a press at (x, y) is to the buttons drawn; None: on none of them (it may be on the picture).
pub(super) fn button_pressed(drawn: &Buttons, session: u64, x: i32, y: i32) -> Option<Pressed> {
    let on = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    // The settings sheet lies over everything else.
    let what = if let Some(sheet) = drawn.sheet.as_ref().filter(|s| on(&s.at)) {
        if on(&sheet.camera) { Pressed::Camera } else { sheet.tiles.iter().position(on).map_or(Pressed::Sheet, Pressed::Tile) }
    } else if drawn.more.as_ref().is_some_and(on) {
        Pressed::More
    } else if drawn.back.as_ref().is_some_and(on) {
        Pressed::Control(false)
    } else if drawn.control.as_ref().is_some_and(on) {
        Pressed::Control(!drawn.held)
    } else if let Some((_, asked)) = drawn.done.as_ref().filter(|(r, _)| on(r)) {
        Pressed::Done(asked.clone())
    } else if drawn.follow.as_ref().is_some_and(on) {
        Pressed::Follow(true)
    } else if drawn.all.as_ref().is_some_and(on) {
        Pressed::Follow(false)
    } else {
        return None;
    };
    Some(if drawn.session == session { what } else { Pressed::Nothing })
}

/// The size of the agent desktop a session's pictures are of; where its guest does not say (one from before
/// it did), the picture's own.
pub(super) fn desk_size(live: &Live, f: &Frame) -> (i32, i32) {
    let fit = |v: u32| v.min(i32::MAX as u32) as i32;
    if live.screen_width > 0 && live.screen_height > 0 { (fit(live.screen_width), fit(live.screen_height)) } else { (f.w, f.h) }
}

/// How many pixels of an agent desktop of the size `desk` one unit of a 96 DPI window shows, the whole
/// desktop in the picture's place: the camera's measure for room round what it goes in on.
pub(super) fn unit(hwnd: HWND, desk: (i32, i32)) -> f64 {
    let k = scale(hwnd);
    let pr = picture_rect(layout(client(hwnd), k).room, desk);
    if pr.right > pr.left { desk.0 as f64 * k as f64 / (pr.right - pr.left) as f64 } else { 0.0 }
}

/// The part of the agent desktop a frame's picture shows (x, y, w, h): all of it, or the part the guest says it
/// cut out (`Live::crop`), as far as that is on the desktop (the file is the agent desktop's: nothing in it is
/// taken as it comes). A part with nothing on the desktop: all of it. `desk`: the desktop's size
/// (`desk_size`: the picture's own for a guest from before it told the screen's).
pub(super) fn part_shown(live: &Live, desk: (i32, i32)) -> [i32; 4] {
    let all = [0, 0, desk.0, desk.1];
    live.crop.and_then(|c| doppel_proto::clamp_rect(c, all)).unwrap_or(all)
}

/// A point of the window as a pixel of the agent desktop, of which the picture drawn in `pr` shows `part`
/// (x, y, w, h). Off the picture: none, or with `near` the pixel of the picture nearest to it.
fn on_picture(pr: RECT, part: [i32; 4], x: i32, y: i32, near: bool) -> Option<(i32, i32)> {
    if pr.right <= pr.left || pr.bottom <= pr.top {
        return None;
    }
    let (x, y) = if near { (x.clamp(pr.left, pr.right - 1), y.clamp(pr.top, pr.bottom - 1)) } else { (x, y) };
    if x < pr.left || x >= pr.right || y < pr.top || y >= pr.bottom {
        return None;
    }
    let ax = (x - pr.left) as f64 * part[2] as f64 / (pr.right - pr.left) as f64;
    let ay = (y - pr.top) as f64 * part[3] as f64 / (pr.bottom - pr.top) as f64;
    Some((part[0].saturating_add(ax as i32), part[1].saturating_add(ay as i32)))
}

/// The picture as the last paint drew it: where in the window, which part of the agent desktop (x, y, w, h),
/// and of which session.
pub(super) type Pictured = (RECT, [i32; 4], u64);
/// A picture's place in the window and the part of the agent desktop it shows: what turns a point of the
/// window into a pixel of the desktop.
pub(super) type Mapping = (RECT, [i32; 4]);

/// The session on screen as one number, for "is that still the one this was drawn for": its folder and its
/// id together. Two desktops may tell the same id (what a mailbox's files say is not trusted), and a button
/// drawn for the one must not act on the other. 0: none shows.
pub(super) fn shown_id(shown: &Option<(String, PathBuf, Live)>) -> u64 {
    use std::hash::{Hash, Hasher};
    shown.as_ref().map_or(0, |(_, dir, l)| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (dir, l.session).hash(&mut h);
        h.finish() | 1
    })
}

/// Where the picture on screen is and what it shows, for a point the person presses: what the last paint drew
/// (`drawn`), when that was of the session that is shown now (`session`). Never the frame that came since and
/// is not painted yet: it may show another part of the desktop, and the person pressed what they saw.
fn seen(drawn: Option<Pictured>, session: Option<u64>) -> Option<Mapping> {
    drawn.filter(|d| Some(d.2) == session).map(|(pr, part, _)| (pr, part))
}

/// The picture on screen, for a new press or a turn of the wheel.
pub(super) fn seen_now(s: &State) -> Option<Mapping> {
    seen(s.pictured.get(), s.shown.is_some().then(|| shown_id(&s.shown)))
}

/// Window pixels -> agent desktop pixels, on the picture on screen only.
pub(super) fn to_agent(s: &State, x: i32, y: i32) -> Option<(i32, i32)> {
    let (pr, part) = seen_now(s)?;
    on_picture(pr, part, x, y, false).filter(|_| on_card(pr, s.corner.get(), x, y))
}

/// Whether the pixel (x, y) of the picture's place `pr` is of the picture: not in a corner beyond its rounding
/// (`radius`), where the window's ground shows and nothing of the agent desktop is seen.
pub(super) fn on_card(pr: RECT, radius: f32, x: i32, y: i32) -> bool {
    let (left, top, right, bottom) = (pr.left as f32, pr.top as f32, pr.right as f32, pr.bottom as f32);
    let radius = radius.clamp(0.0, ((right - left) / 2.0).min((bottom - top) / 2.0).max(0.0));
    // The pixel's middle, and the point nearest to it of the picture less its rounding all round: in a corner
    // that is the middle of the corner's circle.
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (cx, cy) = (px.clamp(left + radius, right - radius), py.clamp(top + radius, bottom - radius));
    (px - cx).powi(2) + (py - cy).powi(2) <= radius * radius
}

/// A place of the press that is held, on the picture it began on (`Ctl::press_on`): a drag whose picture is
/// replaced by one of another part of the desktop goes on where it was, and does not jump. `near`: off that
/// picture it stays at its edge.
pub(super) fn of_press(s: &State, x: i32, y: i32, near: bool) -> Option<(i32, i32)> {
    let (pr, part) = s.ctl.press_on?;
    on_picture(pr, part, x, y, near)
}

/// The picture's place in the window: in the middle of its room (`Layout::room`), with the shape of the agent
/// desktop (`desk`, its size).
pub(super) fn picture_rect(room: RECT, desk: (i32, i32)) -> RECT {
    let f = Frame { w: desk.0.max(1), h: desk.1.max(1), bgra: Vec::new(), n: 0 };
    // Never less than nothing: a window too small for its header and status line has no room for the picture.
    let (aw, ah) = ((room.right - room.left).max(0) as f64, (room.bottom - room.top).max(0) as f64);
    let k = (aw / f.w as f64).min(ah / f.h as f64);
    // At least a pixel each way where there is room at all: a picture much wider than high (a part of the
    // desktop one pixel high) would round to nothing, and then it has no place and no point of it can be clicked.
    let least = if aw >= 1.0 && ah >= 1.0 { 1 } else { 0 };
    let (w, h) = (((f.w as f64 * k) as i32).max(least).min(aw as i32), ((f.h as f64 * k) as i32).max(least).min(ah as i32));
    let (x, y) = (room.left + (aw as i32 - w) / 2, room.top + (ah as i32 - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_off_the_picture_stays_at_its_edge() {
        // The picture of a 2000 x 1000 desktop, drawn at half its size from (10, 20).
        let (pr, screen) = (RECT { left: 10, top: 20, right: 1010, bottom: 520 }, [0, 0, 2000, 1000]);
        assert_eq!(on_picture(pr, screen, 10, 20, false), Some((0, 0)));
        assert_eq!(on_picture(pr, screen, 510, 270, false), Some((1000, 500)));
        assert_eq!(on_picture(pr, screen, 1010, 270, false), None);
        assert_eq!(on_picture(pr, screen, 9, 270, false), None);
        // A drag that leaves the picture: the last pixel of the desktop on that side, never one outside it.
        assert_eq!(on_picture(pr, screen, 5000, 270, true), Some((1998, 500)));
        assert_eq!(on_picture(pr, screen, -40, -40, true), Some((0, 0)));
        assert_eq!(on_picture(pr, screen, 510, 9000, true), Some((1000, 998)));
        // A picture 1280 wide and 1 high in a narrower window still has a place, and its one row can be clicked.
        let thin = picture_rect(RECT { left: 0, top: 0, right: 800, bottom: 600 }, (1280, 1));
        assert_eq!((thin.right - thin.left, thin.bottom - thin.top), (800, 1));
        assert_eq!(on_picture(thin, [0, 50, 1280, 1], 400, thin.top, false), Some((640, 50)));
        // No room for the picture: nowhere.
        assert_eq!(on_picture(RECT { left: 10, top: 20, right: 10, bottom: 20 }, screen, 10, 20, true), None);
    }

    #[test]
    fn a_press_is_placed_by_the_picture_that_was_painted() {
        let pr = RECT { left: 0, top: 0, right: 800, bottom: 500 };
        let drawn = Some((pr, [100, 100, 400, 250], 7));
        // The session on screen is the one painted: by that picture, whatever frame came since.
        assert_eq!(seen(drawn, Some(7)), Some((pr, [100, 100, 400, 250])));
        let (at, part) = seen(drawn, Some(7)).unwrap();
        assert_eq!(on_picture(at, part, 400, 250, false), Some((300, 225)), "the middle of the part that is seen");
        // A drag that began on the part at (1000, 600) goes on by that part when the whole desktop is painted
        // meanwhile: six pixels on in the window are six pixels on there, not a jump across the desktop.
        let began = (pr, [1000, 600, 800, 500]);
        assert_eq!(on_picture(began.0, began.1, 400, 250, true), Some((1400, 850)));
        assert_eq!(on_picture(began.0, began.1, 406, 250, true), Some((1406, 850)));
        // Another session's picture, or none painted yet: nowhere.
        assert_eq!(seen(drawn, Some(8)), None);
        assert_eq!(seen(drawn, None), None);
        assert_eq!(seen(None, Some(7)), None);
    }

    #[test]
    fn a_picture_of_a_part_of_the_desktop_is_that_part() {
        let live = |crop| Live { screen_width: 1920, screen_height: 1200, crop, ..Default::default() };
        assert_eq!(part_shown(&live(None), (1920, 1200)), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([100, 100, 400, 300])), (1920, 1200)), [100, 100, 400, 300]);
        // What the file says is cut to the desktop; a part with nothing on it is all of the desktop.
        assert_eq!(part_shown(&live(Some([1800, 1100, 400, 300])), (1920, 1200)), [1800, 1100, 120, 100]);
        assert_eq!(part_shown(&live(Some([5000, 0, 10, 10])), (1920, 1200)), [0, 0, 1920, 1200]);
        assert_eq!(part_shown(&live(Some([0, 0, -5, i32::MIN])), (1920, 1200)), [0, 0, 1920, 1200]);
        // The middle of a 400 x 300 picture of the part at (100, 100) is (300, 250) on the desktop, not the
        // middle of the desktop.
        let pr = RECT { left: 0, top: 0, right: 800, bottom: 600 };
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 400, 300, false), Some((300, 250)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 0, 0, false), Some((100, 100)));
        assert_eq!(on_picture(pr, [100, 100, 400, 300], 9000, 9000, true), Some((499, 399)), "never past the part that shows");
    }

    #[test]
    fn a_press_is_judged_by_the_buttons_that_were_drawn() {
        let room = RECT { left: 0, top: 0, right: 640, bottom: 400 };
        let told = |ws: &[(u64, &str)]| ws.iter().map(|&(hwnd, t)| doppel_proto::Minimized { hwnd, title: t.into(), pid: hwnd as u32 + 1, began: hwnd * 10 }).collect::<Vec<_>>();
        let list = chips(room, 1.0, &told(&[(11, "A"), (22, "B"), (33, "C"), (44, "D")]));
        // Each button carries its own window's handle, in order, as many as fit.
        assert_eq!(list.iter().map(|c| (c.hwnd, c.title.as_str())).collect::<Vec<_>>(), [(11, "A"), (22, "B"), (33, "C")]);
        assert_eq!(list.iter().map(|c| c.at).collect::<Vec<_>>(), chip_rects(room, 1.0, 3));
        let long = "x".repeat(500);
        assert!(chips(room, 1.0, &told(&[(1, long.as_str())]))[0].title.chars().count() == doppel_proto::MINIMIZED_TITLE);
        let (x, y) = (list[0].at.left + 5, list[0].at.top + 5);
        let drawn = Chips { session: 7, live: true, list: list.clone() };
        // The first button drawn is A's, whatever the list has become since (B alone would stand there now).
        assert_eq!(chip_pressed(&drawn, 7, true, x, y), Some(Some(&list[0])));
        assert_eq!(chip_pressed(&drawn, 7, true, list[1].at.left, list[1].at.top).and_then(|c| c.map(|c| c.hwnd)), Some(22));
        // Whose it was told as goes with the button, to be sent back with the press.
        assert_eq!(list[1].owner, (23, 220));
        // Beside the buttons: not theirs.
        assert_eq!(chip_pressed(&drawn, 7, true, list[2].at.right, y), None);
        assert_eq!(chip_pressed(&drawn, 7, true, x, list[0].at.top - 1), None);
        // On a button that does nothing: the control is not this window's (any more), the session on screen is
        // another one, or the button was drawn dim (control asked for, not confirmed yet).
        assert_eq!(chip_pressed(&drawn, 7, false, x, y), Some(None));
        assert_eq!(chip_pressed(&drawn, 8, true, x, y), Some(None));
        assert_eq!(chip_pressed(&Chips { live: false, ..drawn }, 7, true, x, y), Some(None));
        assert_eq!(chip_pressed(&Chips::default(), 0, true, x, y), None);
    }

    #[test]
    fn minimized_windows_get_buttons_as_far_as_they_fit() {
        let room = RECT { left: 0, top: 0, right: 640, bottom: 400 };
        let r = chip_rects(room, 1.0, 8);
        assert_eq!(r.len(), 3, "three of 200 fit in 640");
        assert!(r.iter().all(|c| c.bottom <= room.bottom && c.top >= 0 && c.right <= room.right));
        assert!(r.windows(2).all(|p| p[0].right < p[1].left));
        assert!(chip_rects(room, 1.0, 0).is_empty() && chip_rects(RECT::default(), 1.0, 3).is_empty());
        // On a screen at 150 % they are half as big again, so fewer fit.
        assert_eq!(chip_rects(room, 1.5, 8).len(), 2);
        assert_eq!(chip_rects(room, 1.5, 8)[0], RECT { left: 9, top: 349, right: 309, bottom: 391 });
    }

    #[test]
    fn the_picture_has_no_place_in_a_window_without_room() {
        let f = Frame { w: 1920, h: 1080, bgra: Vec::new(), n: 0 };
        // Minimized (no client area at all), and lower than its header and status line.
        for area in [RECT::default(), RECT { left: 0, top: 0, right: 400, bottom: 30 }, RECT { left: 0, top: 0, right: 400, bottom: 100 }] {
            let r = picture_rect(layout(area, 1.0).room, (f.w, f.h));
            assert!(r.right == r.left && r.bottom == r.top, "{area:?}: {r:?}");
        }
        let r = picture_rect(RECT { left: 0, top: 0, right: 960, bottom: 540 }, (f.w, f.h));
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 960, 540));
    }

    #[test]
    fn the_picture_keeps_its_aspect_in_the_middle_of_its_room() {
        let f = Frame { w: 1920, h: 1200, bgra: Vec::new(), n: 0 };
        // A window 1270 x 708: the room is 950 x 600 at (15, 59) (the log takes 290 at the right), and the width
        // is what limits the picture.
        let l = layout(RECT { left: 0, top: 0, right: 1270, bottom: 708 }, 1.0);
        let r = picture_rect(l.room, (f.w, f.h));
        assert_eq!((r.right - r.left, r.bottom - r.top), (950, 593));
        assert_eq!((r.left, r.top), (15, 59 + (600 - 593) / 2));
        assert!(r.top >= l.head.bottom && r.bottom <= l.foot.top);
    }

    #[test]
    fn a_corner_beyond_the_pictures_rounding_is_not_the_picture() {
        let pr = RECT { left: 100, top: 50, right: 300, bottom: 150 };
        // Square corners: every pixel of its place.
        assert!(on_card(pr, 0.0, 100, 50) && on_card(pr, 0.0, 299, 149));
        // Rounded by 10: the corner's own pixel and the one a pixel in and down are ground; further in, picture.
        for (x, y) in [(100, 50), (101, 51), (299, 50), (298, 51), (100, 149), (299, 149), (298, 148)] {
            assert!(!on_card(pr, 10.0, x, y), "({x}, {y})");
        }
        for (x, y) in [(103, 53), (296, 53), (103, 146), (296, 146), (100, 60), (110, 50), (299, 100), (200, 149), (200, 100)] {
            assert!(on_card(pr, 10.0, x, y), "({x}, {y})");
        }
        // A rounding larger than the picture is as large as fits; a picture of no size has no pixel.
        assert!(on_card(RECT { left: 0, top: 0, right: 8, bottom: 4 }, 100.0, 4, 2) && !on_card(RECT { left: 0, top: 0, right: 8, bottom: 4 }, 100.0, 0, 0));
    }

    #[test]
    fn what_was_drawn_for_one_desktop_is_not_of_another_with_the_same_session_number() {
        let live = Live { session: 7, ..Default::default() };
        let (a, b) = (Some(("a".to_string(), PathBuf::from("a"), live.clone())), Some(("b".to_string(), PathBuf::from("b"), live.clone())));
        assert_ne!(shown_id(&a), shown_id(&b));
        assert_eq!(shown_id(&a), shown_id(&Some(("another name".to_string(), PathBuf::from("a"), live.clone()))));
        assert_ne!(shown_id(&a), shown_id(&Some(("a".to_string(), PathBuf::from("a"), Live { session: 8, ..live }))));
        assert!(shown_id(&a) != 0 && shown_id(&None) == 0);
        // A button and a picture drawn for the one are nothing of the other.
        let drawn = Buttons { session: shown_id(&a), control: Some(RECT { left: 0, top: 0, right: 10, bottom: 10 }), ..Default::default() };
        assert_eq!(button_pressed(&drawn, shown_id(&a), 5, 5), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, shown_id(&b), 5, 5), Some(Pressed::Nothing));
        let pictured = Some((RECT { left: 0, top: 0, right: 10, bottom: 10 }, [0, 0, 10, 10], shown_id(&a)));
        assert!(seen(pictured, Some(shown_id(&a))).is_some() && seen(pictured, Some(shown_id(&b))).is_none());
    }

    #[test]
    fn a_button_turns_the_control_only_as_it_said() {
        // "Take": only while this window only watches.
        assert!(control_pressed(true, false, false));
        assert!(!control_pressed(true, true, false) && !control_pressed(true, true, true));
        // "Hand back": only while its control is confirmed, not one that is only asked for (again).
        assert!(control_pressed(false, true, true));
        assert!(!control_pressed(false, true, false) && !control_pressed(false, false, false));
    }

    #[test]
    fn a_press_on_a_button_is_judged_by_what_was_drawn() {
        let r = |left, top| RECT { left, top, right: left + 100, bottom: top + 30 };
        let asked = doppel_proto::Hold { person: false, reason: Some("sign in".into()), since_ms: 5 };
        let drawn = Buttons { session: 7, follow: None, all: None, more: None, sheet: None, held: false, control: Some(r(1000, 7)), back: Some(r(700, 70)), done: Some((r(400, 200), asked.clone())) };
        assert_eq!(button_pressed(&drawn, 7, 1000, 7), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, 7, 1099, 36), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&drawn, 7, 1100, 36), None, "beside it");
        // "Back to watching" in the bar is the same as the header's button; the rest of the bar only covers
        // the picture: a press there does nothing, and is not a press on the picture.
        assert_eq!(button_pressed(&drawn, 7, 750, 80), Some(Pressed::Control(false)), "it only hands back");
        // Drawn while this window had control: the header's button hands back too.
        let held = Buttons { session: 7, held: true, control: Some(r(1000, 7)), ..Default::default() };
        assert_eq!(button_pressed(&held, 7, 1000, 7), Some(Pressed::Control(false)));
        // The bar that says where input goes is drawn round "back": a press on the rest of it is on the picture.
        assert_eq!(button_pressed(&drawn, 7, 699, 80), None);
        assert_eq!(button_pressed(&drawn, 7, 320, 80), None);
        // "Done" carries the request it was drawn for.
        assert_eq!(button_pressed(&drawn, 7, 450, 210), Some(Pressed::Done(asked)));
        // Drawn for another session than the one on screen now: a press on any of them does nothing.
        for (x, y) in [(1000, 7), (750, 80), (450, 210)] {
            assert_eq!(button_pressed(&drawn, 8, x, y), Some(Pressed::Nothing));
        }
        assert_eq!(button_pressed(&Buttons::default(), 0, 5, 5), None);
        // The camera's switch: its two sides.
        // The settings sheet lies over what is under it: a press in it is its camera row, one of its tiles,
        // or the sheet itself, never the button or the bar it covers; beside it, what is there.
        let more = RECT { left: 1116, top: 7, right: 1148, bottom: 37 };
        let sheet = look::sheet_rects(RECT { left: 0, top: 0, right: 1160, bottom: 44 }, more, 1.0, 2);
        let drawn = Buttons { session: 7, more: Some(more), sheet: Some(sheet), control: Some(r(1100, 50)), ..Default::default() };
        assert_eq!(button_pressed(&drawn, 7, 1130, 20), Some(Pressed::More));
        assert_eq!(button_pressed(&drawn, 7, sheet.camera.left + 5, sheet.camera.top + 5), Some(Pressed::Camera));
        assert_eq!(button_pressed(&drawn, 7, 1105, 55), Some(Pressed::Sheet), "the control button drawn under the sheet is not pressed");
        for (i, t) in sheet.tiles.iter().enumerate() {
            assert_eq!(button_pressed(&drawn, 7, t.left, t.top), Some(Pressed::Tile(i)));
            assert_eq!(button_pressed(&drawn, 7, t.right - 1, t.bottom - 1), Some(Pressed::Tile(i)));
        }
        assert_eq!(button_pressed(&drawn, 7, sheet.tiles[0].right + 2, sheet.tiles[0].top + 5), Some(Pressed::Sheet), "between two tiles");
        assert_eq!(button_pressed(&drawn, 7, sheet.at.left - 1, sheet.at.top + 50), None);
        // Drawn for another session: nothing of it is pressed.
        assert_eq!(button_pressed(&drawn, 8, sheet.tiles[3].left + 5, sheet.tiles[3].top + 5), Some(Pressed::Nothing));
        // Without the sheet, what was under it is pressed again.
        let closed = Buttons { sheet: None, ..drawn };
        assert_eq!(button_pressed(&closed, 7, 1105, 55), Some(Pressed::Control(true)));
        assert_eq!(button_pressed(&closed, 7, sheet.tiles[5].left + 5, sheet.tiles[5].top + 5), None);
        let drawn = Buttons { session: 7, follow: Some(r(800, 7)), all: Some(r(900, 7)), ..Default::default() };
        assert_eq!((button_pressed(&drawn, 7, 850, 20), button_pressed(&drawn, 7, 950, 20)), (Some(Pressed::Follow(true)), Some(Pressed::Follow(false))));
        assert_eq!(button_pressed(&drawn, 8, 850, 20), Some(Pressed::Nothing));
    }
}
