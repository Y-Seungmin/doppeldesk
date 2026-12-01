//! The window drawn: the session's picture with the agent's pointer, lock and name tag over it, the header, the log,
//! the status line and what it says, the bars and the toast, the settings sheet; or the empty screen.

use super::*;

/// The ground of the screen that waits for a session, where it has room for it (`look::waits_art`): the
/// window's own colour, and over it Pel in lines, as high as the body and at its right, faint. Whether it was
/// drawn: then the screen's parts stand beside it.
fn waits_ground(canvas: &mut Canvas, l: &look::Layout, art: Option<&Frame>) -> bool {
    let Some(art) = art.filter(|a| look::waits_art(l, a.w, a.h)) else { return false };
    let body = l.body;
    canvas.fill(body, look::WIN, 1.0);
    let high = (body.bottom - body.top) as f32;
    let wide = high * art.w as f32 / art.h.max(1) as f32;
    let over = [body.right as f32 - wide, body.top as f32, body.right as f32, body.bottom as f32];
    canvas.group(body, 0.55, 1.0, (0.0, 0.0), (0.0, 0.0));
    // (The picture's own ground, for the part of the body left of it.)
    canvas.fill(body, (0x0a, 0x0a, 0x0c), 1.0);
    let drawn = canvas.picture(SLOT_WAITS, art.pixels(), body, over, 0.0, false);
    canvas.ungroup();
    drawn
}

pub(super) fn pointer_now(s: &State, now: Instant) -> (f64, f64) {
    let Some(to) = s.to else { return s.from.unwrap_or((0.0, 0.0)) };
    let Some(from) = s.from else { return to };
    // Slow, fast, slow, as what moves across a screen; there at once where nothing moves.
    let e = mv::IN_OUT.at(mv::share(s.glide_start, now, GLIDE.as_millis() as u64)) as f64;
    (from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e)
}

/// The name beside the pointer.
const TAG: Font = Font::text(11.0, 600);

/// How long the bar that says where input goes stays once control is taken: it lies over the top of the
/// picture, where the person may have to click (a browser's tabs and address are there).
const CONTROL_BAR: Duration = Duration::from_secs(4);
/// How long the picture's edge is lit after its session is heard from again, and how long the status line
/// says so.
pub(super) const BACK_FLASH: Duration = Duration::from_millis(700);
pub(super) const BACK_SAID: Duration = Duration::from_secs(5);
/// An action newer than this is the agent at work; after it, the agent waits.
const AT_WORK: Duration = Duration::from_secs(5);

/// Whether the bar that says where input goes shows now.
pub(super) fn control_bar(ctl: &Ctl, now: Instant) -> bool {
    ctl.on && ctl.say.acked && ctl.since.is_some_and(|t| now.saturating_duration_since(t) < CONTROL_BAR)
}

/// Whether that bar is drawn now: not while the person composes (`composing`), whose composition it would cover
/// where the caret is under it. When it goes away stays as it was (`control_bar`).
fn bar_drawn(ctl: &Ctl, composing: &str, now: Instant) -> bool {
    control_bar(ctl, now) && composing.is_empty()
}

/// What the status line says: the colour of its dot, the colour of its word, the word for the state, what is
/// said after it, since when that is so (said as how long ago), and a problem to say with it. `held`: the
/// person has control or is taking it; `composing`: what their IME composes is said.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    dot: Rgb,
    ink: Rgb,
    pub(super) word: &'static str,
    said: String,
    when: Option<Instant>,
    problem: Option<String>,
    pub(super) held: bool,
    pub(super) composing: bool,
}

impl Line {
    /// The line while nothing shows.
    pub(super) fn waiting() -> Line {
        Line { dot: look::DIM, ink: look::FG, word: W::Idle.s(), said: String::new(), when: None, problem: None, held: false, composing: false }
    }

    /// What is said after the word: what happened, and after it a problem (with what goes between them), apart:
    /// the problem is kept whole where what happened is cut.
    fn text(&self) -> (String, String) {
        let said = match self.when {
            Some(t) => format!("{} · {}", self.said, ago(t.elapsed())),
            None => self.said.clone(),
        };
        match &self.problem {
            Some(p) if said.is_empty() => (said, p.clone()),
            Some(p) => (said, format!(" · ({p})")),
            None => (said, String::new()),
        }
    }
}

/// The status line of the window as it is now.
pub(super) fn status(s: &State, asking: Option<&doppel_proto::Hold>) -> Line {
    let agent = s.agent.1;
    // What the IME composes, where the picture shows no caret and no press: said here.
    let composing = s.ctl.on
        && s.ctl.say.acked
        && s.lost.is_none()
        && !s.ime.text.is_empty()
        && matches!((&s.frame, &s.shown), (Some(f), Some((_, _, live))) if ime_place(s, live, f, Instant::now()) == ime::Place::Status);
    let (dot, ink, word, said) = match (&s.shown, &s.action) {
        (None, _) => (look::DIM, look::FG, W::Idle.s(), String::new()),
        _ if s.lost.is_some() => (look::AMBER, look::AMBER, W::Lost.s(), W::LostSaid.s().to_string()),
        _ if s.ctl.on && !s.ctl.say.acked => (agent, agent, W::TakingOver.s(), W::TakingOverSaid.s().to_string()),
        // What is composed alone: the words of control before it left no room for it at the least width.
        _ if composing => (agent, agent, W::InControl.s(), W::Composing.with(&[("text", &s.ime.text)])),
        _ if s.ctl.on => (agent, agent, W::InControl.s(), W::InControlSaid.s().to_string()),
        _ if asking.is_some() => (agent, agent, W::Asking.s(), W::AskingSaid.with(&[("reason", asking.and_then(|h| h.reason.as_deref()).unwrap_or(W::NoReason.s()))])),
        _ if s.ctl.hold.as_ref().is_some_and(|h| h.person) => (look::MUT, look::FG, W::OtherWindowInControl.s(), W::AgentPaused.s().to_string()),
        (_, Some((_, Some(t)))) if t.elapsed() < AT_WORK => (look::OK, look::OK, W::Working.s(), String::new()),
        _ => (look::DIM, look::FG, W::Idle.s(), String::new()),
    };
    // Heard from again: said first for a while, whatever the state (what the agent asks is in its bar too).
    // Then what the agent did last, where nothing more pressing is said.
    let (said, when) = match (&s.shown, &s.action, s.back) {
        (None, ..) => (said, None),
        (_, _, Some(t)) if s.lost.is_none() && t.elapsed() < BACK_SAID => (W::Reconnected.s().to_string(), Some(t)),
        _ if !said.is_empty() => (said, None),
        (_, Some((a, t)), _) => (if a.is_failed() { W::FailedSaid.with(&[("what", &describe(a))]) } else { describe(a) }, *t),
        _ => (W::NothingDoneYet.s().to_string(), None),
    };
    Line { dot, ink, word, said, when, problem: s.ctl.problem.as_deref().map(problem_text), held: s.ctl.on, composing }
}

/// What the camera looks at on the agent desktop (x, y, w, h), and whether it films it: without a camera (a
/// session from before the guest told its desktop's size), what the frame has.
fn camera(s: &State, live: &Live, desk_px: (i32, i32), now: Instant) -> (bool, [f64; 4]) {
    let filmed = live.screen_width > 0 && live.screen_height > 0 && s.cam.view(now)[2] >= 1.0;
    (filmed, if filmed { s.cam.view(now) } else { part_shown(live, desk_px).map(f64::from) })
}

/// Where what the IME composes goes (`ime::place`), by the part of the agent desktop the picture shows: what the
/// camera looks at, of what the frame has, on the desktop.
fn ime_place(s: &State, live: &Live, f: &Frame, now: Instant) -> ime::Place {
    let desk_px = desk_size(live, f);
    let (view, part) = (camera(s, live, desk_px, now).1, part_shown(live, desk_px).map(f64::from));
    let (l, t) = (view[0].max(part[0]).max(0.0), view[1].max(part[1]).max(0.0));
    let r = (view[0] + view[2]).min(part[0] + part[2]).min(desk_px.0 as f64);
    let b = (view[1] + view[3]).min(part[1] + part[3]).min(desk_px.1 as f64);
    ime::place(live.caret, s.ime.pressed, [l, t, (r - l).max(0.0), (b - t).max(0.0)])
}

/// How much of the toast of a session that opened at `since` is there at `now`: it comes, stays, and goes.
pub(super) fn toast_level(since: Instant, now: Instant) -> f32 {
    if now.saturating_duration_since(since) < TOAST_STAYS { mv::OUT.at(mv::share(since, now, TOAST_MOVES)) } else { 1.0 - mv::OUT.at(mv::share(since + TOAST_STAYS, now, TOAST_MOVES)) }
}

/// How large a tile of the settings sheet is drawn, `since` it was pressed: a little smaller, and back.
pub(super) fn pressed_size(since: Instant, now: Instant) -> f32 {
    let down = mv::OUT.at(mv::share(since, now, PRESS));
    let up = mv::OUT.at(mv::share(since + Duration::from_millis(PRESS), now, PRESS));
    1.0 - 0.05 * (down - up)
}

/// Draw the window. True when it has to be drawn once more: its drawing surface was lost and is made anew.
pub(super) fn paint(s: &State, hwnd: HWND) -> bool {
    let area = client(hwnd);
    let now = Instant::now();
    // The window's own parts take a tint of the backdrop: a soft copy of the picture over all of the window,
    // or the colour. A backdrop that was just chosen comes softly (`glass`: how much of one is there), over
    // the one before it (`before`, and how much of the new one is over it: `crossed`).
    let glass = s.mv.walled.level(now);
    let before = s.mv.wall.as_ref().filter(|(w, t)| w.shows() && mv::share(*t, now, WALL_CROSS) < 1.0);
    let crossed = before.map_or(1.0, |(_, t)| mv::EASE.at(mv::share(*t, now, WALL_CROSS)));
    // The log of a session that begins to show slides in from the right.
    let whole_window = look::Layout { glass, ..layout(area, scale(hwnd)) };
    let l = match s.mv.opened.filter(|_| s.shown.is_some()) {
        Some(t) => whole_window.slid(mv::DRAWER.at(mv::share(t, now, SLIDES))),
        None => whole_window,
    };
    let k = l.k;
    let mut canvas = s.canvas.borrow_mut();
    if !canvas.begin(hwnd, area.right - area.left, area.bottom - area.top, k) {
        return false; // minimized: nothing to draw on
    }
    canvas.clear(look::WIN);
    let tint = |canvas: &mut Canvas, wall: &Wall, slot: usize, level: f32| match (&wall.tint, wall.colour) {
        (Some(t), _) if level > 0.0 => {
            let over = back::cover(t.w as f64, t.h as f64, (area.right - area.left) as f64, (area.bottom - area.top) as f64).map(|v| v as f32);
            if level < 1.0 {
                canvas.group(area, level, 1.0, (0.0, 0.0), (0.0, 0.0));
            }
            canvas.picture(slot, t.pixels(), area, over, 0.0, false);
            if level < 1.0 {
                canvas.ungroup();
            }
        }
        (None, Some(c)) => canvas.fill(area, back::tinted(look::WIN, c), level),
        _ => {}
    };
    if let Some((was, _)) = before {
        tint(&mut canvas, was, SLOT_TINT_WAS, glass);
    }
    tint(&mut canvas, &s.wall, SLOT_TINT, if before.is_some() { glass * crossed } else { glass });

    // The picture this paint draws, kept for the person's presses once it is on screen (below); and so what
    // can be pressed beside it.
    let mut pictured = None;
    let mut corner = 0.0;
    let mut buttons = Buttons::default();
    let mut drawn = Chips::default();
    let mut more = None;
    let in_control = s.ctl.on && s.ctl.say.acked;
    let asking = asked(s).filter(|_| s.shown.is_some());
    let last = s.last.as_ref().map(|(who, t)| W::LastSession.with(&[("who", who.as_str()), ("ago", &ago(t.elapsed()))])).unwrap_or_default();
    if let (Some(f), Some((name, _, live))) = (&s.frame, &s.shown) {
        let lost = s.lost.is_some();
        // A session that is not heard from: its picture, and what is drawn on it, is dimmed (`dim`: how
        // much, as it goes dim and comes back).
        let dim = s.mv.dim.level(now);
        let colour = look::mix(s.agent.1, dimmed(s.agent.1), dim);
        buttons.session = shown_id(&s.shown);
        // The camera is of this desktop (a session from before the guest told its desktop's size has none).
        let desk_px = desk_size(live, f);
        let (filmed, view) = camera(s, live, desk_px, now);
        // (And of a person who lets it follow: turned off in the settings, it has no switch.)
        let switch = (filmed && s.camera).then(|| look::Switch { follow: s.cam.mode == cam::Mode::Follow, all: s.cam.mode == cam::Mode::All, frozen: s.cam.frozen() });
        let place = desk(name, live);
        let head = look::Head { name: &s.agent.0, colour: s.agent.1, place: &place, control: in_control, camera: switch, open: s.sheet.is_some(), age: mv::age(s.mv.opened, now) };
        let head = look::header(&canvas, &l, &head);
        (buttons.control, buttons.follow, buttons.all, buttons.more) = (Some(head.control), head.follow, head.all, Some(head.more));
        buttons.held = in_control;
        more = Some(head.more);
        // The log: as many of its rows as show, each with how long ago it was.
        let rows: Vec<look::Row> = s
            .log
            .iter()
            // More than fit: while new rows make room for themselves the last ones are still there, going
            // under the line below (the rows are cut there).
            .take(look::rows_drawn(&l, s.log.iter().map(|(_, t)| mv::age(Some(*t), now))))
            .map(|(event, t)| {
                let (sign, what, detail) = row_of(event);
                look::Row { sign, what, detail, when: ago(t.elapsed()), age: mv::age(Some(*t), now) }
            })
            .collect();
        // Under it, how many actions there were: said anew with each.
        let (counted, foot_level) = s.mv.foot.shown(now);
        let foot = match (&s.action, *counted) {
            (Some((_, Some(t))), n) if n > 0 => (if n == 1 { W::FootOneAgo } else { W::FootManyAgo }).with(&[("n", &n.to_string()), ("ago", &ago(t.elapsed()))]),
            (Some(_), n) if n > 0 => (if n == 1 { W::FootOne } else { W::FootMany }).with(&[("n", &n.to_string())]),
            _ => W::NoActionsYet.s().to_string(),
        };
        look::side(&canvas, &l, s.agent.1, s.action.as_ref().map_or(0, |(a, _)| a.n), &rows, (&foot, foot_level));
        let pr = picture_rect(l.room, desk_px);
        // The part of the desktop the frame's picture is of, and the part the picture's place shows: what the
        // camera looks at (whole pixels when it rests), or without a camera what the frame has.
        let part = part_shown(live, desk_px);
        let (sx, sy) = ((pr.right - pr.left) as f64 / view[2].max(1.0), (pr.bottom - pr.top) as f64 / view[3].max(1.0));
        // Agent desktop pixels -> window pixels.
        let spot = |p: (f64, f64)| ((pr.left as f64 + (p.0 - view[0]) * sx), (pr.top as f64 + (p.1 - view[1]) * sy));
        let over = |part: [i32; 4]| {
            let (a, z) = (spot((part[0] as f64, part[1] as f64)), spot((part[0] as f64 + part[2] as f64, part[1] as f64 + part[3] as f64)));
            [a.0 as f32, a.1 as f32, z.0 as f32, z.1 as f32]
        };
        let (on, whole) = (over(part), over([0, 0, desk_px.0, desk_px.1]));
        // f64 -> i32 saturates; adding then clamps to a range far outside any window, so nothing overflows later.
        let near = |v: f64| v.clamp(-100_000.0, 100_000.0) as i32;
        let map = |p: (f64, f64)| (near(spot(p).0), near(spot(p).1));
        // Where the frame does not have all that shows (the camera goes out, and the guest's next picture is
        // not here yet), the last picture of the whole desktop is drawn under it.
        let short = on[0] > pr.left as f32 + 0.5 || on[1] > pr.top as f32 + 0.5 || on[2] < pr.right as f32 - 0.5 || on[3] < pr.bottom as f32 - 0.5;
        let radius = look::CARD_RADIUS * k;

        // Light round the picture, under it: amber that comes and goes slowly while the session is not
        // heard from, green for a moment when it is again.
        let flash = s.back.map(|t| mv::OUT.at(mv::share(t, now, BACK_FLASH.as_millis() as u64))).filter(|gone| *gone < 1.0);
        canvas.clip(l.scr);
        if let Some(turned) = s.lost.and_then(|t| mv::turn(t, now, BREATH)) {
            let breath = if turned < 0.5 { mv::EASE_IN_OUT.at(2.0 * turned) } else { 1.0 - mv::EASE_IN_OUT.at(2.0 * turned - 1.0) };
            canvas.glow(look::grown(pr, px(k, 2.0)), radius + 2.0 * k, 26.0 * k, look::AMBER, 0.14 * breath);
            canvas.frame_round(look::grown(pr, px(k, 6.0)), radius + 6.0 * k, 4.0 * k, look::AMBER, 0.2 * breath);
        }
        if let Some(gone) = flash {
            canvas.glow(look::grown(pr, px(k, 2.0)), radius + 2.0 * k, 36.0 * k * (1.0 - gone), look::OK, 0.3 * (1.0 - gone));
        }
        canvas.unclip();

        // The picture of a session that begins to show opens from a line across its middle.
        let opened = mv::IN_OUT.at(s.mv.opened.map_or(1.0, |t| mv::share(t, now, OPENS)));
        if opened < 1.0 {
            let (middle, half) = ((pr.top + pr.bottom) as f32 / 2.0, ((pr.bottom - pr.top) as f32 / 2.0 + 2.0 * k) * opened);
            canvas.round(RECT { left: pr.left - px(k, 2.0), top: (middle - half).floor() as i32, right: pr.right + px(k, 2.0), bottom: (middle + half).ceil() as i32 }, radius);
        }

        // The desktop, once for every look of it that shows now (`passes`): as its picture has it, or
        // (`wall`) with this window's own backdrop behind its windows; as it is, or as one that is not heard
        // from (`lost`).
        let desktop = |canvas: &mut Canvas, wall: Option<(&Wall, usize)>, lost: bool| -> bool {
            let Some((wall, slot)) = wall else {
                // The desktop as its picture has it; where that is short, on the desktop's own colour.
                if short {
                    let ground = (0x26, 0x2a, 0x33);
                    canvas.fill_round(pr, radius, if lost { dimmed(ground) } else { ground }, 1.0);
                    if let Some(u) = &s.under {
                        canvas.picture(SLOT_UNDER, u.pixels(), pr, whole, radius, lost);
                    }
                }
                return canvas.picture(SLOT_FRAME, f.pixels(), pr, on, radius, lost);
            };
            // A desktop whose picture is put together of its windows on a plain ground: instead of that
            // ground this window's own backdrop, as large as the desktop, and on it each window where the
            // guest says it is, the one at the back first, with a shadow under it.
            canvas.round(pr, radius);
            match (&wall.picture, wall.colour) {
                (Some(p), _) => {
                    let c = back::cover(p.w as f64, p.h as f64, (whole[2] - whole[0]) as f64, (whole[3] - whole[1]) as f64).map(|v| v as f32);
                    canvas.picture(slot, p.pixels(), pr, [whole[0] + c[0], whole[1] + c[1], whole[0] + c[2], whole[1] + c[3]], 0.0, lost);
                }
                (None, Some(c)) => canvas.fill(pr, if lost { dimmed(c) } else { c }, 1.0),
                _ => {}
            }
            // A unit of the window, as large as the camera shows the desktop now.
            let zoom = k * s.cam.zoom(now) as f32;
            // (As many as a guest tells at most, those in front: the list is the agent desktop's own.)
            for w in live.windows[..live.windows.len().min(doppel_proto::WINDOWS_MAX)].iter().rev() {
                // What lies wholly inside the window's frame: the picture's pixels at its edge are part ground.
                let (a, z) = (spot((w.rect[0] as f64, w.rect[1] as f64)), spot((w.rect[2] as f64, w.rect[3] as f64)));
                let at = RECT { left: near((a.0 + 0.5).ceil()), top: near((a.1 + 0.5).ceil()), right: near((z.0 - 0.5).floor()), bottom: near((z.1 - 0.5).floor()) };
                if at.right <= at.left || at.bottom <= at.top {
                    continue;
                }
                // Beside what shows, its shadow may still reach in (36 wide, 14 lower): only a window farther
                // off than that is left out. (What is drawn beside the picture's place is cut by its layer.)
                let reach = (50.0 * zoom).ceil() as i32;
                if at.right <= pr.left - reach || at.bottom <= pr.top - reach || at.left >= pr.right + reach || at.top >= pr.bottom + reach {
                    continue;
                }
                if w.kind == doppel_proto::WinKind::Normal {
                    canvas.shadow(at, 0.0, 36.0 * zoom, (14.0 * zoom) as i32, 0.5);
                }
                canvas.shadow(at, 0.0, 6.0 * zoom, (2.0 * zoom) as i32, 0.3);
                canvas.clip(at);
                if let Some(u) = s.under.as_ref().filter(|_| short) {
                    canvas.picture(SLOT_UNDER, u.pixels(), pr, whole, 0.0, lost);
                }
                canvas.picture(SLOT_FRAME, f.pixels(), pr, on, 0.0, lost);
                canvas.unclip();
            }
            canvas.unround();
            true
        };
        let pass = |canvas: &mut Canvas, wall: Option<(&Wall, usize)>, lost: bool, level: f32| -> bool {
            if level <= 0.0 {
                return false;
            }
            if level < 1.0 {
                canvas.group(pr, level, 1.0, (0.0, 0.0), (0.0, 0.0));
            }
            let there = desktop(canvas, wall, lost);
            if level < 1.0 {
                canvas.ungroup();
            }
            there
        };
        // With a backdrop only a desktop whose picture is put together of its windows.
        let wall_now = (live.composed && s.wall.shows()).then_some((&s.wall, SLOT_WALL));
        let wall_was = before.filter(|_| live.composed).map(|(w, _)| (w, SLOT_WALL_WAS));
        let mut copied = false;
        if wall_now.is_none() || glass < 1.0 {
            copied |= pass(&mut canvas, None, dim >= 1.0, 1.0);
        }
        if let Some(was) = wall_was {
            copied |= pass(&mut canvas, Some(was), dim >= 1.0, glass);
        }
        if let Some(wall) = wall_now {
            copied |= pass(&mut canvas, Some(wall), dim >= 1.0, if wall_was.is_some() { glass * crossed } else { glass });
        }
        if dim > 0.0 && dim < 1.0 {
            pass(&mut canvas, wall_now, true, dim);
        }
        // A picture that could not be drawn is not there: no point of the window is a point of it. Nor is
        // one that still opens: only a band of it shows, and a press beside the band would be on nothing seen.
        pictured = (copied && opened >= 1.0).then_some((pr, view.map(|v| v.round() as i32), shown_id(&s.shown)));
        corner = radius;
        // The line round the picture says whose turn it is: the agent's colour while what the person clicks and
        // types goes to the agent desktop, amber while the session is not heard from.
        match (lost, in_control) {
            (true, _) => look::card_edge(&canvas, k, pr, 2.0, look::AMBER, 1.0),
            (_, true) => look::card_edge(&canvas, k, pr, 2.0, s.agent.1, 1.0),
            _ => look::card_edge(&canvas, k, pr, 1.0, look::EDGE, 1.0),
        }
        if let Some(gone) = flash {
            look::card_edge(&canvas, k, pr, 3.0, look::OK, 1.0 - gone);
        }
        // The window a drag holds, where it is going: the picture follows a moment later.
        let going = match s.ctl.press {
            Some((_, at, _, _, Some(to))) => outline(s.ctl.say.held, at, to),
            _ => s.ctl.left.map(|(r, _)| r),
        };
        if let Some([left, top, right, bottom]) = going {
            let (a, z) = (map((left as f64, top as f64)), map((right as f64, bottom as f64)));
            canvas.clip(pr);
            canvas.frame(RECT { left: a.0 - 1, top: a.1 - 1, right: z.0, bottom: z.1 }, look::line(k, 2.0), colour, 1.0);
            canvas.unclip();
        }
        // What marks the agent's action is drawn on the picture only: a point outside the part that shows is
        // not marked in the margin beside it.
        canvas.clip(pr);
        if let Some((rect, at, t)) = s.lock {
            let target = match rect {
                Some([left, top, right, bottom]) => {
                    let (a, z) = (map((left as f64, top as f64)), map((right as f64, bottom as f64)));
                    RECT { left: a.0, top: a.1, right: z.0, bottom: z.1 }
                }
                None => {
                    let ((cx, cy), half) = (map(at), px(k, 18.0));
                    RECT { left: cx - half, top: cy - half, right: cx + half, bottom: cy + half }
                }
            };
            // A control can be far larger than the picture (or off it): only the part near the picture counts.
            let target = RECT {
                left: target.left.max(pr.left - 24),
                top: target.top.max(pr.top - 24),
                right: target.right.min(pr.right + 24),
                bottom: target.bottom.min(pr.bottom + 24),
            };
            if target.right > target.left && target.bottom > target.top {
                draw_lock(&canvas, k, target, colour, t, s.ring.is_some_and(|(_, rt)| rt == t), now);
            }
        }
        // A click: a ring that goes out from it and fades.
        if let Some(((rx, ry), t)) = s.ring
            && now >= t
            && now < t + RING
        {
            let gone = mv::OUT.at((now - t).as_secs_f32() / RING.as_secs_f32());
            let size = 0.4 + 1.2 * gone;
            canvas.ring(map((rx, ry)), 19.0 * k * size, 2.0 * k * size, colour, 0.9 * (1.0 - gone));
        }
        // What the person's IME is composing (only while this window's control is confirmed): at the caret of
        // the agent desktop, else beside the last press. Under the pointer.
        s.ime.drawn.set((in_control && !s.ime.text.is_empty()).then(|| ime::draw(&canvas, &s.wic, (&s.ime.text, colour), ime_place(s, live, f, now), pr, &spot, (f, part))).flatten());
        if s.to.is_some() {
            let (x, y) = map(pointer_now(s, now));
            draw_pointer(&canvas, k, x, y, colour, darker(colour), 1.0);
            let map = (filmed && s.mv.map.level(now) > 0.0).then(|| look::minimap_at(k, pr, (desk_px.0 as f64, desk_px.1 as f64))).flatten();
            draw_tag(&canvas, k, (x, y), &s.agent.0, (colour, look::mix(look::WHITE, dimmed(look::WHITE), dim)), pr, map);
        }
        canvas.unclip();
        // Zoomed in: where on the desktop that is, and how much (it comes up softly, and goes so).
        let mapped = s.mv.map.level(now);
        if filmed && mapped > 0.0 {
            let windows: Vec<[i32; 4]> = live.windows.iter().filter(|w| w.kind == doppel_proto::WinKind::Normal).map(|w| w.rect).collect();
            look::faded(&canvas, pr, mapped, (0.0, 6.0 * k * (1.0 - mapped)), || look::minimap(&canvas, k, pr, (desk_px.0 as f64, desk_px.1 as f64), view, &windows, colour));
        }
        if opened < 1.0 {
            canvas.unround();
        }

        // Minimized windows, over the picture's bottom edge: bright while the guest has confirmed this window's
        // control (a click brings one back), dim otherwise, also while control is only asked for. What is drawn
        // is kept: a press is judged by it (`chip_pressed`).
        drawn = Chips { session: shown_id(&s.shown), live: in_control, list: chips(l.room, k, &live.minimized) };
        for Chip { at, title, .. } in &drawn.list {
            let (ground, ink) = if drawn.live { (look::WIN3, look::FG) } else { (look::WIN2, look::DIM) };
            canvas.fill_round(*at, px(k, 6.0) as f32, ground, 1.0);
            canvas.frame_round(*at, px(k, 6.0) as f32, look::line(k, 1.0), look::EDGE, 1.0);
            let sign = RECT { left: at.left + px(k, 8.0), right: at.left + px(k, 24.0), ..*at };
            canvas.text(sign, "\u{E921}", Font::icon(10.0), ink, true);
            let label = RECT { left: sign.right + px(k, 4.0), right: at.right - px(k, 8.0), ..*at };
            canvas.text(label, &doppel_proto::plain(title, doppel_proto::MINIMIZED_TITLE), look::SMALL, ink, false);
        }

        // One bar over the top of the picture, for what the person has to know now. The bar of a session
        // that is not heard from, and the one the agent asks with, come down softly; the first goes so too.
        let comes = |level: f32, what: &dyn Fn()| look::faded(&canvas, l.scr, level, (0.0, -10.0 * k * (1.0 - level)), what);
        let unheard = || {
            // Where nothing moves the ring stands.
            let turn = s.lost.and_then(|t| mv::turn(t, now, 700)).unwrap_or(0.0);
            let (ground, edge) = Bar::WARN;
            look::info_bar(&canvas, &l, &Bar { lead: Lead::Spinner(turn), bold: W::LostBold.s(), text: W::LostText.s(), link: "", ground, edge });
        };
        if lost {
            comes(s.mv.unheard.level(now), &unheard);
        } else if let Some(hold) = asking {
            let level = s.mv.asks.level(now);
            let (_, done) = look::ask_rects(l.scr, k);
            comes(level, &|| look::ask_bar(&canvas, &l, s.agent.1, hold.reason.as_deref().unwrap_or(W::NoReason.s())));
            // Its button is pressed where it is drawn: once the bar has come.
            buttons.done = (level >= 1.0 && done.right > done.left).then(|| (done, hold.clone()));
        } else if bar_drawn(&s.ctl, &s.ime.text, now) {
            let (ground, edge) = Bar::PLAIN;
            let bar = Bar { lead: Lead::Icon('\u{E946}'), bold: "", text: W::ControlBar.s(), link: W::BackLink.s(), ground, edge };
            buttons.back = look::info_bar(&canvas, &l, &bar).1;
        } else {
            comes(s.mv.unheard.level(now), &unheard);
        }
        // The screen that showed before the session goes softly.
        if let Some(gone) = s.mv.emptied.map(|t| mv::OUT.at(mv::share(t, now, EMPTY_GOES))).filter(|gone| *gone < 1.0) {
            let body = whole_window.body;
            canvas.group(body, 1.0 - gone, 1.0 - 0.02 * gone, ((body.left + body.right) as f32 / 2.0, (body.top + body.bottom) as f32 / 2.0), (0.0, 0.0));
            let art = waits_ground(&mut canvas, &whole_window, s.waits.as_ref());
            look::empty(&canvas, &whole_window, &s.known, &last, None, art);
            canvas.ungroup();
        }
    } else {
        // It comes softly (after a session that ended).
        let there = s.mv.empty.map_or(1.0, |t| mv::OUT.at(mv::share(t, now, EMPTY_GOES)));
        if there < 1.0 {
            canvas.group(l.body, there, 1.0, (0.0, 0.0), (0.0, 0.0));
        }
        let art = waits_ground(&mut canvas, &l, s.waits.as_ref());
        look::empty(&canvas, &l, &s.known, &last, (!mv::still()).then(|| mv::age(s.mv.empty, now)), art);
        if there < 1.0 {
            canvas.ungroup();
        }
    }

    // The status line: what it says no more goes, then what it says now comes; its dot is that of now.
    let (line, level) = s.mv.status.shown(now);
    let dot = s.mv.status.get().dot;
    let ping = s.action.as_ref().filter(|_| s.mv.status.get().word == W::Working.s()).and_then(|(_, t)| mv::turn((*t)?, now, PING));
    let (act, problem) = line.text();
    look::chrome(&canvas, &l, &look::Status { dot, ink: line.ink, word: line.word, act: &act, problem: &problem, hint: if s.ctl.on { W::HintGiveBack.s() } else { W::HintTake.s() }, level, ping });
    // The toast of a session that just opened, over the header.
    if let (Some(level), Some((name, _, live))) = (s.mv.toast.map(|t| toast_level(t, now)).filter(|level| *level > 0.0), &s.shown) {
        let top = ((area.left + area.right) as f32 / 2.0, (l.head.top + px(k, 24.0)) as f32);
        canvas.group(area, level, 0.97 + 0.03 * level, (top.0, top.1 + 30.0 * k), (0.0, -16.0 * k * (1.0 - level)));
        look::toast(&canvas, &l, &s.agent.0, s.agent.1, &desk(name, live));
        canvas.ungroup();
    }
    // The settings sheet, over everything else: it grows from its button, and goes back to it.
    let sheet = s.mv.sheet.level(now);
    if let (Some(more), Some(tiles)) = (more, s.sheet.as_ref().or(s.mv.gone.as_ref()).filter(|_| sheet > 0.0)) {
        let note = look::note_lines(&canvas, k, note_of(&s.backdrop));
        let at = look::sheet_rects(l.head, more, k, note.len());
        fn tile<'a>(picture: Option<&'a Frame>, ground: Rgb, sign: Option<char>, words: &'a str, label: &'a str, off: bool) -> look::Tile<'a> {
            look::Tile { picture: picture.map(Frame::pixels), ground, sign, words, label, off }
        }
        let windows = |i: usize| tile(tiles[i].as_ref(), look::WIN, None, "", "", tiles[i].is_none());
        let file = tiles[5].as_ref();
        let shown = [
            tile(tiles[0].as_ref(), back::desk_colour(), None, "", W::TileAuto.s(), false),
            tile(tiles[1].as_ref(), look::WIN, None, "", W::TilePel.s(), false),
            windows(2),
            windows(3),
            windows(4),
            tile(file, look::WIN, file.is_none().then_some('\u{E8E5}'), if file.is_none() { W::TileFile.s() } else { "" }, "", false),
            tile(None, s.plain, None, W::TilePlain.s(), "", false),
            tile(None, (0x26, 0x2a, 0x33), None, W::TileAsIs.s(), "", false),
        ];
        // The ring of the one that is chosen comes as that of the one before goes.
        let ring = s.mv.chose.map_or(1.0, |(_, t)| mv::EASE.at(mv::share(t, now, CHOSEN)));
        let was = s.mv.chose.map(|(was, _)| (was, 1.0 - ring)).filter(|(_, left)| *left > 0.0);
        let pressed = s.mv.pressed.map(|(i, t)| (i, pressed_size(t, now)));
        if sheet < 1.0 {
            canvas.group(look::grown(at.at, px(k, 60.0)), sheet, 0.96 + 0.04 * sheet, (at.at.right as f32, at.at.top as f32), (0.0, -4.0 * k * (1.0 - sheet)));
        }
        look::sheet(&mut canvas, k, &at, look::Sheet { camera: s.mv.follows.level(now), colour: s.agent.1, tiles: shown, chosen: tile_of(&s.backdrop), ring, was, pressed, note: &note }, SLOT_TILE);
        if sheet < 1.0 {
            canvas.ungroup();
        }
        // Pressed only while it is open (one that goes is pressed no more), and its row and tiles only once
        // it has come: on the way they are drawn smaller and higher than where a press would be judged. Until
        // then a press on it is on the sheet, and does nothing.
        // (And a little higher than where it will be: that strip is the sheet's too, so that a press on
        // what shows of it does not close it.)
        let parts = if sheet >= 1.0 { at } else { look::SheetAt { at: RECT { top: at.at.top - px(k, 4.0), ..at.at }, camera: RECT::default(), tiles: [RECT::default(); 8] } };
        buttons.sheet = s.sheet.is_some().then_some(parts);
    }
    // Only what got onto the screen is what the person sees: when the paint is lost, the picture and the
    // buttons of the paint before are still there, and presses are still judged by them.
    // What this paint drew on its way (a line that was said just now, by a key) is drawn at its end too,
    // whenever the next tick comes.
    if in_motion(s, now) {
        s.moved.set(true);
    }
    match canvas.end() {
        Ok(()) => {
            s.pictured.set(pictured);
            s.corner.set(corner);
            *s.chips.borrow_mut() = drawn;
            *s.buttons.borrow_mut() = buttons;
            false
        }
        Err(again) => again,
    }
}

/// Corner brackets closing in on `target` until the pointer arrives at `at`, a tint on the click, then a fade.
fn draw_lock(canvas: &Canvas, k: f32, target: RECT, colour: Rgb, at: Instant, click: bool, now: Instant) {
    let Some(since) = now.checked_duration_since(at.checked_sub(LOCK_EARLY).unwrap_or(at)) else { return };
    if since > LOCK_EARLY + LOCK_HOLD + LOCK_FADE {
        return;
    }
    let close = (since.as_secs_f64() / LOCK_CLOSE.as_secs_f64()).min(1.0);
    let close = 1.0 - (1.0 - close).powi(3);
    let fade = 1.0 - (since.saturating_sub(LOCK_EARLY + LOCK_HOLD).as_secs_f64() / LOCK_FADE.as_secs_f64()).min(1.0);
    let pad = ((16.0 * (1.0 - close) + 5.0) * k as f64) as i32;
    let (l, t, r, b) = (target.left - pad, target.top - pad, target.right + pad, target.bottom + pad);
    let arm = ((r - l).min(b - t) / 3).clamp(px(k, 6.0), px(k, 14.0));
    let pressed = click && now >= at && now < at + RING;
    if pressed {
        let t = (now - at).as_secs_f64() / RING.as_secs_f64();
        canvas.fill(target, colour, (0.30 * (1.0 - t)) as f32);
    }
    let width = look::line(k, if pressed { 4.0 } else { 3.0 });
    // A line of an odd width lies on the middle of its pixels.
    let on = if width as i32 % 2 == 1 { 0.5 } else { 0.0 };
    for (cx, cy, dx, dy) in [(l, t, 1, 1), (r, t, -1, 1), (l, b, 1, -1), (r, b, -1, -1)] {
        let p = |x: i32, y: i32| (x as f32 + on, y as f32 + on);
        canvas.lines(&[p(cx, cy + dy * arm), p(cx, cy), p(cx + dx * arm, cy)], width, colour, fade as f32);
    }
}

/// The agent's name in a small coloured tag below and right of the pointer, kept inside the picture and off the
/// map of a zoomed-in desktop (`clear`, drawn over it later).
fn draw_tag(canvas: &Canvas, k: f32, at: (i32, i32), name: &str, (colour, ink): (Rgb, Rgb), inside: RECT, clear: Option<RECT>) {
    let r = tag_at(at, (canvas.width(name, TAG) + px(k, 14.0), px(k, 18.5)), k, inside, clear);
    canvas.fill_round(r, px(k, 5.0) as f32, colour, 1.0);
    canvas.text(r, name, TAG, ink, true);
}

/// Where the tag `size` large goes for the pointer at `at`: below and right of it, left of it at the picture's
/// right edge and above it at its bottom; where that meets `clear`, the first of left, above, or both that does not;
/// where all of them do (the pointer on the map), left of the map, else above it. Only a place inside the picture
/// counts; where none is, the first.
fn tag_at(at: (i32, i32), (w, h): (i32, i32), k: f32, inside: RECT, clear: Option<RECT>) -> RECT {
    let (right, left) = (at.0 + px(k, 16.0), at.0 - w - px(k, 4.0));
    let (below, above) = (at.1 + px(k, 20.0), at.1 - h - px(k, 4.0));
    let place = |x: i32, y: i32| RECT { left: x, top: y, right: x + w, bottom: y + h };
    let meets = |r: &RECT| clear.is_some_and(|c| r.left < c.right && c.left < r.right && r.top < c.bottom && c.top < r.bottom);
    let x = if right + w > inside.right { left } else { right };
    let y = if below + h > inside.bottom { above } else { below };
    let off = clear.map(|c| [(c.left - w - px(k, 4.0), y), (x, c.top - h - px(k, 4.0))]).into_iter().flatten();
    let fits = |r: &RECT| r.left >= inside.left && r.top >= inside.top && r.right <= inside.right && r.bottom <= inside.bottom;
    [(x, y), (left, y), (x, above), (left, above)].into_iter().chain(off).map(|(x, y)| place(x, y)).find(|r| !meets(r) && fits(r)).unwrap_or(place(x, y))
}

/// An arrow whose tip is at (x, y).
fn draw_pointer(canvas: &Canvas, k: f32, x: i32, y: i32, fill: Rgb, outline: Rgb, alpha: f32) {
    const SHAPE: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 20.0), (5.5, 15.0), (9.0, 23.0), (12.5, 21.5), (9.0, 13.8), (16.0, 13.8)];
    let points = SHAPE.map(|(dx, dy)| (x as f32 + dx * k, y as f32 + dy * k));
    canvas.polygon(&points, fill, outline, 1.5 * k, alpha);
}

fn place(source: &str) -> String {
    if source == "sandbox" { W::Sandbox.s().into() } else { W::HiddenDesktop.s().into() }
}

/// Where a session's desktop is and how big, as the header says it.
pub(super) fn desk(source: &str, live: &Live) -> String {
    match (live.screen_width, live.screen_height) {
        (0, _) | (_, 0) => place(source),
        (w, h) => format!("{} · {w}×{h}", place(source)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_of_a_control_goes_away_by_itself() {
        let now = Instant::now();
        let mut ctl = Ctl { on: true, since: Some(now), ..Default::default() };
        assert!(!control_bar(&ctl, now), "asked for, not given yet: no bar");
        ctl.say.acked = true;
        assert!(control_bar(&ctl, now) && control_bar(&ctl, now + CONTROL_BAR - Duration::from_millis(1)));
        assert!(!control_bar(&ctl, now + CONTROL_BAR));
        ctl.on = false;
        assert!(!control_bar(&ctl, now));
    }

    #[test]
    fn the_bar_of_a_control_is_not_drawn_over_what_is_composed() {
        let now = Instant::now();
        let mut ctl = Ctl { on: true, since: Some(now), ..Default::default() };
        ctl.say.acked = true;
        assert!(bar_drawn(&ctl, "", now));
        assert!(!bar_drawn(&ctl, "가", now), "composing: not drawn");
        assert!(control_bar(&ctl, now), "it still goes away when it would have");
        assert!(!bar_drawn(&ctl, "", now + CONTROL_BAR), "composed and gone by then: it does not come back");
    }

    #[test]
    fn the_name_tag_keeps_off_the_map_of_a_zoomed_in_desktop() {
        let pic = RECT { left: 0, top: 0, right: 1000, bottom: 700 };
        let tag = |at, clear| tag_at(at, (90, 18), 1.0, pic, clear);
        // Below and right; at the right edge left of the pointer; at the bottom above it.
        assert_eq!(tag((100, 100), None), RECT { left: 116, top: 120, right: 206, bottom: 138 });
        assert_eq!(tag((950, 100), None).left, 950 - 90 - 4);
        assert_eq!(tag((100, 690), None).top, 690 - 18 - 4);
        // The map and its chip in the bottom right corner: the tag goes left of the pointer, else above it.
        let map = look::minimap_at(1.0, pic, (1920.0, 1200.0)).unwrap();
        assert!(map.right <= pic.right && map.bottom <= pic.bottom && map.top < map.bottom);
        let (near, low) = ((map.left - 30, map.top + 20), (map.left - 10, map.bottom - 5));
        let meets = |r: RECT| r.left < map.right && map.left < r.right && r.top < map.bottom && map.top < r.bottom;
        assert!(meets(tag(near, None)), "without the map it would lie on it");
        assert!(!meets(tag(near, Some(map))) && tag(near, Some(map)).right <= near.0);
        // Low beside it: no room below, and above on the right would meet it too: left and above.
        assert!(meets(tag(low, None)) && !meets(tag(low, Some(map))) && tag(low, Some(map)).bottom <= low.1);
        // On the map itself, every place by the pointer meets it: beside the map, in the picture.
        let on = tag((985, 680), Some(map));
        assert!(!meets(on) && on.left >= pic.left && on.top >= pic.top && on.right <= map.left, "{on:?} {map:?}");
        // A narrow picture: left of the map would leave the picture; above it does not.
        let (narrow, map) = (RECT { left: 0, top: 0, right: 186, bottom: 332 }, RECT { left: 103, top: 162, right: 173, bottom: 319 });
        let r = tag_at((168, 280), (120, 18), 1.0, narrow, Some(map));
        assert!(r.left >= 0 && r.right <= 186 && r.bottom <= map.top, "{r:?}");
        // A picture too small for the map: none.
        assert_eq!(look::minimap_at(1.0, RECT { left: 0, top: 0, right: 150, bottom: 100 }, (1920.0, 1200.0)), None);
    }

    #[test]
    fn the_status_line_says_how_long_ago_and_what_went_wrong() {
        let line = |said: &str, when: Option<Instant>, problem: Option<&str>| Line { said: said.to_string(), when, problem: problem.map(str::to_string), ..Line::waiting() };
        let text = |l: Line| { let (a, b) = l.text(); (a, b.to_string()) };
        assert_eq!(text(line("", None, None)), (String::new(), String::new()));
        assert_eq!(text(line("에이전트는 멈춰 있음", None, None)), ("에이전트는 멈춰 있음".into(), String::new()));
        assert_eq!(text(line("클릭", Some(Instant::now()), None)), ("클릭 · 방금".into(), String::new()));
        assert_eq!(text(line("", None, Some("안 됨"))), (String::new(), "안 됨".into()));
        assert_eq!(text(line("클릭", Some(Instant::now()), Some("안 됨"))), ("클릭 · 방금".into(), " · (안 됨)".into()));
        // Every backdrop has a tile of its own.
        let tiles: Vec<usize> = [Backdrop::Auto, Backdrop::Pel, Backdrop::Builtin(0), Backdrop::Builtin(2), Backdrop::File(PathBuf::from("a.png")), Backdrop::Colour((1, 2, 3)), Backdrop::None].iter().map(tile_of).collect();
        assert_eq!(tiles, [0, 1, 2, 4, 5, 6, 7]);
    }
}
