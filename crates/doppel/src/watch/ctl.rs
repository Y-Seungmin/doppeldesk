//! The person's control of the agent desktop from this window: taking and handing back, the input passed on (keys,
//! clicks, drags, the wheel), the pointer's shape over the picture, and the problems said when it does not go.

use super::*;

/// The mouse buttons in the `wParam` of a mouse message: left, right, middle and the two at the side (MK_LBUTTON,
/// MK_RBUTTON, MK_MBUTTON, MK_XBUTTON1, MK_XBUTTON2).
const ANY_BUTTON: usize = 0x1 | 0x2 | 0x10 | 0x20 | 0x40;

/// How far (agent desktop pixels, each way) the pointer may be from the point the guest's answer is about for
/// that answer to count: the answer to where the pointer is now comes a moment later, and the shape must not
/// flicker while the pointer moves along a border.
const HOVER_NEAR: i64 = 8;

/// The pointer's shape with no button held: of what the guest said is under the point it was asked about
/// (`over`) while the pointer is still near that point (`at`: where it is now on the agent desktop; None: not
/// over the picture, or not in control).
fn pointer_shape(at: Option<(i32, i32)>, over: Option<doppel_proto::Over>) -> Shape {
    match (at, over) {
        (Some((x, y)), Some(o)) if (x as i64 - o.at[0] as i64).abs() <= HOVER_NEAR && (y as i64 - o.at[1] as i64).abs() <= HOVER_NEAR => Shape::of(o.part),
        _ => Shape::Arrow,
    }
}

/// The pointer's shape while a button is held on the picture: the one it had where the left button went down
/// (`grip`: a border's arrows stay for all of the drag that sizes by it, wherever the pointer goes), the arrow
/// for any other button. Nothing the guest says during the press changes it: an answer may be a drag's before.
fn pressed_shape(button: Button, grip: Shape) -> Shape {
    if button == Button::Left { grip } else { Shape::Arrow }
}

/// The shape the pointer has now over this window's picture.
pub(super) fn shape_now(s: &State) -> Shape {
    if !(s.ctl.on && s.ctl.say.acked) {
        return Shape::Arrow;
    }
    match s.ctl.press {
        Some((button, ..)) => pressed_shape(button, s.ctl.grip),
        None => pointer_shape(s.ctl.hover, s.ctl.say.over),
    }
}

/// The pointer moved over this window with no button held, at (x, y): while the person is in control and it is
/// over the picture (not over a button of this window drawn on it), the guest is asked what is under it there.
fn hover(s: &mut State, x: i32, y: i32) {
    let session = shown_id(&s.shown);
    let own = s.sheet.is_some() || button_pressed(&s.buttons.borrow(), session, x, y).is_some() || chip_pressed(&s.chips.borrow(), session, true, x, y).is_some();
    let at = to_agent(s, x, y).filter(|_| s.ctl.on && s.ctl.say.acked && s.ctl.say.hovers && !own);
    if at != s.ctl.hover {
        s.ctl.hover = at;
        if let Some((x, y)) = at {
            pass(s, Action::Hover { x, y });
            control_tick(s);
        }
    }
}

/// Set the pointer's shape now, when it is not the one set last and the pointer is this window's: over its
/// client area, or anywhere while this window holds the mouse for a drag (Windows asks for the shape only when
/// the pointer moves, and not at all during a drag; the guest's answer comes while it rests). A shape that
/// could not be set now is not taken for set.
pub(super) fn show_shape(s: &mut State, hwnd: HWND) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetCapture;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, IDC_ARROW, SetCursor, WindowFromPoint};
    let shape = shape_now(s);
    if s.ctl.shape == shape {
        return;
    }
    unsafe {
        let (mut p, mut client) = (POINT::default(), RECT::default());
        let mut over = || GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == hwnd && ScreenToClient(hwnd, &mut p).as_bool() && GetClientRect(hwnd, &mut client).is_ok() && p.x >= 0 && p.y >= 0 && p.x < client.right && p.y < client.bottom;
        if (GetCapture() == hwnd || over()) && let Some(cursor) = shape.cursor().or_else(|| LoadCursorW(None, IDC_ARROW).ok()) {
            SetCursor(Some(cursor));
            s.ctl.shape = shape;
        }
    }
}

/// How long the outline of a dragged window stays after the release: about as long as the picture is behind.
pub(super) const OUTLINE_STAYS: Duration = Duration::from_millis(250);

/// Where the frame of the window a drag holds is now (left, top, right, bottom on the agent desktop), by what
/// the guest told of it: drawn at once, since the picture shows the window there only a moment later (said in
/// the third test together, 2026-11-28: "like sound that is late for the video").
/// Only for the drag the guest told it of (`Held::from`): an answer that comes late is of the drag before.
pub(super) fn outline(held: Option<doppel_proto::Held>, at: (i32, i32), to: (i32, i32)) -> Option<[i32; 4]> {
    held.filter(|h| h.from == [at.0, at.1])?.shows(to.0.saturating_sub(at.0), to.1.saturating_sub(at.1))
}

/// Whether a double-click message of `button` is sent as the second press of a double click: only when the
/// click before it, of the same button, was passed on (it was on the picture, and this window had control).
/// Otherwise it is a click by itself: its first press never reached the agent desktop.
/// And only on the picture that click was made on (`on`: the one on screen now): the same place of the window
/// on another picture (another part of the desktop, another size) is another place of the agent desktop,
/// which never had the first click.
fn second_press(clicked: Option<(Button, Mapping)>, button: Button, on: Option<Mapping>) -> bool {
    clicked.is_some_and(|(b, m)| b == button && Some(m) == on)
}

/// Whole notches of the wheel (at most 10 at once) out of what was turned so far; the rest is kept in `rest`.
fn wheel_notches(rest: &mut i32, delta: i32) -> i32 {
    *rest += delta;
    let n = (*rest / 120).clamp(-10, 10);
    *rest -= n * 120;
    n
}

/// The character a WM_CHAR unit completes, if any: a unit by itself, or the second half of a pair whose first
/// half was kept in `high`. Control characters are not typed text (keys bring them).
fn typed(high: &mut Option<u16>, unit: u16) -> Option<char> {
    let c = match (high.take(), unit) {
        (_, 0xD800..=0xDBFF) => {
            *high = Some(unit);
            return None;
        }
        (Some(h), 0xDC00..=0xDFFF) => char::decode_utf16([h, unit]).next()?.ok()?,
        _ => char::from_u32(unit as u32)?,
    };
    (!c.is_control()).then_some(c)
}

/// The agent asked for the person and nobody is in control yet.
/// Only for the session on screen: what was read for another one (the window has just switched) shows no request.
pub(super) fn asked(s: &State) -> Option<&doppel_proto::Hold> {
    let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
    s.ctl.hold.as_ref().filter(|h| !h.person && !s.ctl.on && here.is_some() && s.ctl.hold_of == here)
}

/// Whether a click on "done" answers: only when the request shown on the button (`shown`) is still the one the
/// session has now (`now`, read at the click): the same asking, since the same time, for the same thing. Anything
/// else (taken back, asked anew, a person in control, another session) is not what the person saw and pressed.
fn done_answers(shown: Option<&doppel_proto::Hold>, now: Option<&doppel_proto::Hold>) -> bool {
    shown.is_some_and(|s| !s.person) && shown == now
}

/// Button, agent desktop point, window point, double click, and for a drag that is passed on while it is made
/// (`drag_part`) the agent desktop point passed on last.
pub(super) type Press = (Button, (i32, i32), (i32, i32), bool, Option<(i32, i32)>);

/// What a pointer move during a left press is of the drag that is passed on while it is made (`DragLive`): its
/// begin once the press has moved more than a few pixels (`far`: until then it may be a click), then a move for
/// every new place (`passed`: the one passed on last).
fn drag_part(passed: Option<(i32, i32)>, far: bool, to: (i32, i32)) -> Option<DragPart> {
    match passed {
        None => far.then_some(DragPart::Begin),
        Some(last) => (to != last).then_some(DragPart::Move),
    }
}

/// The most characters one type_text carries: the guest's inbox holds 4096 bytes, and 500 stay under it however
/// they are written (tools.rs types an agent's text in such pieces too). One too big for it would be dropped whole.
const TEXT_PIECE: usize = 500;

/// Add an input to those not sent yet. Typed characters in a row become one type_text, of `TEXT_PIECE` characters
/// at most (what the IME commits at once too: a sentence spoken into it), the next ones the next. Of a drag that is
/// passed on while it is made only the latest place waits: the guest takes one batch at a time, and a window taken
/// through every place the pointer has been would fall behind it.
fn queue(pending: &mut Vec<Action>, a: Action) {
    if let Action::TypeText { text } = &a {
        for c in text.chars() {
            match pending.last_mut() {
                Some(Action::TypeText { text: last }) if last.chars().count() < TEXT_PIECE => last.push(c),
                _ => pending.push(Action::TypeText { text: c.into() }),
            }
        }
        return;
    }
    match (&a, pending.last_mut()) {
        (Action::DragLive { part: DragPart::Move | DragPart::End, .. }, Some(last @ Action::DragLive { part: DragPart::Move, .. })) => *last = a,
        // Of the questions about what is under the pointer, only the one about where it is now, wherever the
        // older ones wait among the input.
        (Action::Hover { .. }, _) => {
            pending.retain(|waits| !matches!(waits, Action::Hover { .. }));
            pending.push(a);
        }
        _ => pending.push(a),
    }
}

/// Input for the agent desktop, sent with the next batch. Asked for control, not given it yet (the guest has not
/// answered): nothing is passed on.
fn pass(s: &mut State, a: Action) {
    if s.ctl.say.acked {
        queue(&mut s.ctl.pending, a);
    }
}

/// What the IME committed, as the person typed it (`ime::Ime::composed` decides whether it goes on).
pub(super) fn commit(s: &mut State, text: String) {
    pass(s, Action::TypeText { text });
}

/// The mouse was taken from this window (another one came to the front) while a button was held on the
/// picture: that press is over. One that had not moved is no click any more (a release that comes here later,
/// after the other window let go of the mouse, clicks nothing); a drag that was passed on will not get its
/// release here, so it ends where it was last. True when one did.
pub(super) fn capture_lost(s: &mut State) -> bool {
    let Some((_, at, _, _, Some(last))) = s.ctl.press.take() else { return false };
    s.ctl.left = outline(s.ctl.say.held, at, last).map(|r| (r, Instant::now()));
    pass(s, Action::DragLive { from_x: at.0, from_y: at.1, to_x: last.0, to_y: last.1, part: DragPart::End });
    true
}

/// The person leaves control: the desktop is handed back to the agent with the next thing sent.
fn leave(ctl: &mut Ctl) {
    ctl.on = false;
    ctl.say.turn(false);
    ctl.pending.clear();
    let_go(ctl);
    ctl.problem = None;
}

/// The press that is held is one no more, and the mouse it took (`SetCapture`) is let go of with it: its
/// button may still be down, and until that came up this window would go on getting the mouse of a control
/// that is over.
fn let_go(ctl: &mut Ctl) {
    if ctl.press.take().is_some() {
        let _ = unsafe { ReleaseCapture() };
    }
}

/// The window is closed. A person in control hands the desktop back first, as with ctrl+]: without that the
/// guest only notices the silence, and the agent is told "their viewer went away without handing back" (the
/// second test together, 2026-11-27). The hand-back waits for the answer to a batch still out, half a second
/// at most: closing is not held up by a guest that does not answer.
pub(super) fn hand_back_on_close(s: &mut State) {
    if s.ctl.on {
        leave(&mut s.ctl);
    }
    let until = Instant::now() + Duration::from_millis(500);
    // Not ended by an error: the batch before may be answered with one (a click on a blocked window), and the
    // hand-back goes out with the next tick all the same; one that could not be written is tried again.
    // Until the guest has answered it, not only until it is written: the window was gone 40 ms after the close
    // and the agent, let in "at once", was refused once in eight times (measured 2026-11-28: the guest had not
    // read the hand-back yet).
    while (s.ctl.say.release || s.ctl.outstanding.is_some()) && Instant::now() < until {
        control_tick(s);
        if s.ctl.say.release || s.ctl.outstanding.is_some() {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// A problem as the status line says it. Those from the agent desktop and from sending (`view::send_control`) are
/// English texts, shared with `doppel view`; this window says them in its own words (`text`). One that is not
/// known is shown as it is.
pub(super) fn problem_text(p: &str) -> String {
    // A batch the agent desktop stopped at one of its inputs (doppel-guest `run_inputs`): what of it ran is not
    // known here (inputs before it, a part of that one: text typed up to a window that stopped answering), so it
    // is said as what may be so, not as why that input failed.
    if p.starts_with("input ") && p.contains(", the rest skipped: ") {
        return W::ProblemMayNotHave.s().to_string();
    }
    const KNOWN: [(&str, W); 13] = [
        ("the viewer had already given up on it", W::ProblemGaveUp),
        ("that input was meant for an earlier session", W::ProblemEarlierSession),
        ("another viewer is in control", W::ProblemOtherViewer),
        ("your control of the agent desktop had ended", W::ProblemControlEnded),
        ("this viewer was given control already", W::ProblemNotReleased),
        ("the agent is stopping this session", W::ProblemStopping),
        ("input is run only from the viewer in control", W::ProblemNotInControl),
        ("expired before it could run", W::ProblemExpired),
        ("this session's helper is from an older doppeldesk", W::ProblemOldHelper),
        ("the agent desktop did not give this viewer control", W::ProblemNotGiven),
        ("some input got no answer", W::ProblemNoAnswer),
        // A write can fail after the batch is in the file (mailbox.rs write_in_place: write_all, then sync_all).
        ("could not write to the agent desktop's input file", W::ProblemMayNotHave),
        ("an input too big to send was dropped", W::ProblemTooBig),
    ];
    match KNOWN.iter().find(|(en, _)| p.starts_with(en)) {
        // The system's own words for why the file could not be written come after the last ": ".
        Some((en, said)) if en.starts_with("could not write") => match p.rsplit_once("): ") {
            Some((_, why)) => format!("{}: {why}", said.s().trim_end_matches('.')),
            None => said.s().to_string(),
        },
        Some((_, said)) => said.s().to_string(),
        None => p.to_string(),
    }
}

fn held(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// Ctrl+], or the header's button: take control of the session on screen, or hand it back.
fn toggle_control(s: &mut State) {
    if s.ctl.on {
        leave(&mut s.ctl);
        s.ime.turned();
    } else if s.shown.as_ref().is_some_and(|(_, _, l)| l.session != 0) && s.frame.is_some() {
        // Only a session on screen that names itself (older helpers do not check where input goes).
        s.ctl.on = true;
        s.ime.turned();
        s.ctl.say.turn(true);
        s.ctl.problem = None;
        s.ctl.pending_for = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
        s.ctl.since = Some(Instant::now());
    } else {
        s.ctl.problem = Some(W::NoScreenToControl.s().into());
    }
    // The camera stops with the key, not with the next tick: a paint between the two would show it farther on.
    s.cam.freeze(s.ctl.on || s.lost.is_some(), Instant::now());
}

/// Ctrl+] as a key message: None when it is not; Some(true) for a press, Some(false) for the key's auto-repeat
/// (lParam bit 30: the key was down already). Keys held down are one press: a repeat taking control back right after
/// it was taken would let the agent go on while the person thinks they have it.
fn bracket(msg: u32, wp: WPARAM, lp: LPARAM, ctrl: bool) -> Option<bool> {
    ((msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && wp.0 == 0xDD && ctrl).then_some(lp.0 & (1 << 30) == 0)
}

/// Keyboard and mouse messages: Ctrl+] toggles control; in control, everything becomes input for the agent desktop.
/// True when the message was used (not passed on, so alt+f4 closes the agent's window, not this one).
pub(super) fn input(s: &mut State, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> bool {
    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
    if let Some(press) = bracket(msg, wp, lp, ctrl) {
        // A repeat is taken too: it is no key for the agent desktop either.
        if press {
            toggle_control(s);
        }
        return true;
    }
    // The settings sheet is closed with Esc; while it is open the wheel turns nothing under it.
    if s.sheet.is_some() && (msg == WM_MOUSEWHEEL || (msg == WM_KEYDOWN && wp.0 == 0x1B)) {
        if msg == WM_KEYDOWN {
            close_sheet(s, false); // a key: at once
        }
        return true;
    }
    let point = || ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK) {
        let (x, y) = point();
        let session = shown_id(&s.shown);
        let pressed = button_pressed(&s.buttons.borrow(), session, x, y);
        let on_button = pressed.is_some();
        let on_sheet = matches!(pressed, Some(Pressed::More | Pressed::Camera | Pressed::Tile(_) | Pressed::Sheet));
        // A press anywhere but in the sheet or on its button closes the sheet, and does nothing else: the
        // button it is on (the header's, "done", the switch) is not pressed.
        if s.sheet.is_some() && !on_sheet {
            close_sheet(s, true);
            return true;
        }
        // A button as it was drawn. Only a press of the left mouse button presses it (the second press of a
        // double click does not: one double click is one turn, not there and back); whichever button was
        // pressed on it, that is not a press on the picture under it.
        match pressed {
            Some(Pressed::Control(take)) if msg == WM_LBUTTONDOWN && control_pressed(take, s.ctl.on, s.ctl.say.acked) => toggle_control(s),
            Some(Pressed::Follow(on)) if msg == WM_LBUTTONDOWN => s.cam.set_follow(on, Instant::now()),
            Some(Pressed::More) if msg == WM_LBUTTONDOWN => {
                if s.sheet.is_some() {
                    close_sheet(s, true);
                } else {
                    (s.sheet, s.mv.gone) = (Some(tiles_of(&s.wic, &s.backdrop)), None);
                    s.mv.sheet.set(true, Instant::now(), true);
                }
            }
            Some(Pressed::Camera) if msg == WM_LBUTTONDOWN => set_camera(s, hwnd, !s.camera),
            Some(Pressed::Tile(i)) if msg == WM_LBUTTONDOWN => {
                s.mv.pressed = Some((i, Instant::now()));
                pick(s, hwnd, i);
            }
            // "Done" without taking control: the person dealt with it some other way, or has nothing to do.
            Some(Pressed::Done(shown)) if msg == WM_LBUTTONDOWN && asked(s).is_some() => {
                // The button was drawn for one request of one session. Look again now: when that is no longer what
                // the session asks, nothing is answered and the window is drawn anew with what it does ask.
                let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
                let fresh = here.as_ref().and_then(|(d, session)| read_hold(d, *session));
                if s.ctl.hold_of == here && done_answers(Some(&shown), fresh.as_ref()) {
                    s.ctl.say.release = true;
                    s.ctl.pending_for = here;
                } else {
                    (s.ctl.hold, s.ctl.hold_of, s.ctl.hold_read) = (fresh, here, Some(Instant::now()));
                    unsafe { let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false); }
                }
            }
            _ => {}
        }
        if on_button {
            return true;
        }
    }
    if !s.ctl.on {
        // Watching: the wheel over the picture zooms, a double click goes between all of the desktop and
        // following the agent. (In control both are the agent desktop's.)
        let Some((pr, _)) = seen_now(s) else { return false };
        let corner = s.corner.get();
        let on = |x: i32, y: i32| x >= pr.left && x < pr.right && y >= pr.top && y < pr.bottom && on_card(pr, corner, x, y);
        match msg {
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: point().0, y: point().1 };
                let _ = unsafe { ScreenToClient(hwnd, &mut p) };
                if !on(p.x, p.y) {
                    return false;
                }
                let notches = wheel_notches(&mut s.turned, ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32);
                let at = ((p.x - pr.left) as f64 / (pr.right - pr.left) as f64, (p.y - pr.top) as f64 / (pr.bottom - pr.top) as f64);
                s.cam.wheel(at, notches, Instant::now());
                return true;
            }
            WM_LBUTTONDBLCLK if on(point().0, point().1) => {
                // A camera that is turned off only goes back out: it follows nothing.
                let now = Instant::now();
                if s.camera || s.cam.zoom(now) > cam::ZOOMED {
                    let (front, unit) = front_unit(s, hwnd);
                    s.cam.toggle(front, unit, now);
                }
                return true;
            }
            _ => return false,
        }
    }
    let ctl = pass;
    match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(c) = crate::watch_input::chord(wp.0 as u16, ctrl, shift, alt) {
                ctl(s, Action::Key { keys: c });
                return true;
            }
            msg == WM_SYSKEYDOWN // let a plain key go on to become WM_CHAR
        }
        // A character typed without an IME (what an IME commits comes with its WM_IME_COMPOSITION, `commit`).
        WM_CHAR => {
            if let Some(c) = typed(&mut s.ctl.high, wp.0 as u16) {
                ctl(s, Action::TypeText { text: c.to_string() });
            }
            true
        }
        WM_SYSCHAR => true,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK => {
            let (x, y) = point();
            let button = match msg {
                WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => Button::Right,
                WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => Button::Middle,
                _ => Button::Left,
            };
            // Another button during a drag that is being passed on is not a new press, wherever it is: the
            // drag goes on, and ends with its own button.
            if matches!(s.ctl.press, Some((.., Some(_)))) {
                return true;
            }
            // A minimized window's button: bring it back (there is no taskbar on the agent desktop). The button
            // as it was drawn, while the guest has confirmed this window's control (the same as its input).
            let session = shown_id(&s.shown);
            let pressed = chip_pressed(&s.chips.borrow(), session, s.ctl.on && s.ctl.say.acked, x, y).map(|c| c.cloned());
            if let Some(chip) = pressed {
                // Only a first press: the second of a double click would be on the button that moved there
                // when the first brought its window back.
                if let (Some(c), WM_LBUTTONDOWN) = (chip, msg) {
                    ctl(s, Action::Window { window: c.title, hwnd: Some(c.hwnd), owner: Some(c.owner), op: doppel_proto::WindowOp::Restore, rect: None });
                }
                let_go(&mut s.ctl);
                s.ctl.clicked = None;
                return true;
            }
            let again = matches!(msg, WM_LBUTTONDBLCLK | WM_RBUTTONDBLCLK | WM_MBUTTONDBLCLK);
            let on = seen_now(s);
            let second = again && second_press(s.ctl.clicked.take(), button, on);
            s.ctl.clicked = None;
            if let Some(at) = to_agent(s, x, y) {
                s.ime.pressed = Some(at); // the composition goes beside it where the caret is not told
                s.ctl.press = Some((button, at, (x, y), second, None));
                s.ctl.grip = pointer_shape(Some(at), s.ctl.say.over);
                s.ctl.press_on = on;
                unsafe { SetCapture(hwnd) };
            }
            true
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            // Only the button that is held ends its press: another one let go meanwhile ended a drag early.
            let released = match msg {
                WM_RBUTTONUP => Button::Right,
                WM_MBUTTONUP => Button::Middle,
                _ => Button::Left,
            };
            if s.ctl.press.is_some_and(|p| p.0 != released) {
                return true;
            }
            let _ = unsafe { ReleaseCapture() };
            let (x, y) = point();
            if let Some((button, at, (x0, y0), double, passed)) = s.ctl.press.take() {
                let action = match (passed, of_press(s, x, y, false)) {
                    // A drag that was passed on while it was made ends where the pointer is.
                    (Some(last), _) => {
                        let to = of_press(s, x, y, true).unwrap_or(last);
                        s.ctl.left = outline(s.ctl.say.held, at, to).map(|r| (r, Instant::now()));
                        Action::DragLive { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, part: DragPart::End }
                    }
                    // A click is sent on release; a press that moved more than a few pixels is a drag.
                    (None, Some(to)) if (x - x0).abs() + (y - y0).abs() > 4 => {
                        Action::Drag { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, button }
                    }
                    // The second press of a double click: its first click went out when that was released.
                    _ => Action::Click { x: at.0, y: at.1, button, double: false, second: double },
                };
                // Passed on (this window has control): a double-click message after it is its second press.
                if s.ctl.say.acked && matches!(action, Action::Click { .. }) {
                    s.ctl.clicked = s.ctl.press_on.map(|on| (button, on));
                }
                ctl(s, action);
            }
            // The pointer rests where the last button was let go, over what the press left there: asked anew
            // (no move comes to ask it), after what was just sent.
            if wp.0 & ANY_BUTTON == 0 {
                s.ctl.hover = None;
                hover(s, x, y);
            }
            true
        }
        WM_MOUSEMOVE => {
            // A left press that has moved is passed on while it moves, so that a window dragged by its title bar
            // or border follows the pointer. Only a move with that button down is of the press.
            let Some((Button::Left, at, (x0, y0), _, passed)) = s.ctl.press else {
                // With no button down at all: one pressed outside the picture and held is no pointer at rest.
                if s.ctl.press.is_none() && wp.0 & ANY_BUTTON == 0 {
                    let (x, y) = point();
                    hover(s, x, y);
                }
                return false;
            };
            let (x, y) = point();
            let Some(to) = of_press(s, x, y, true).filter(|_| wp.0 & 0x1 != 0 && s.ctl.say.acked) else { return false };
            let Some(part) = drag_part(passed, (x - x0).abs() + (y - y0).abs() > 4, to) else { return false };
            if let Some(press) = s.ctl.press.as_mut() {
                press.4 = Some(to);
            }
            if part == DragPart::Begin {
                // The window of the drag before is not this one's: none until the guest tells.
                (s.ctl.say.held, s.ctl.left) = (None, None);
            }
            ctl(s, Action::DragLive { from_x: at.0, from_y: at.1, to_x: to.0, to_y: to.1, part });
            true
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: point().0, y: point().1 };
            let _ = unsafe { ScreenToClient(hwnd, &mut p) };
            let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
            // Only what is turned over the picture, while this window has control, counts.
            if let Some((x, y)) = to_agent(s, p.x, p.y).filter(|_| s.ctl.say.acked) {
                let notches = wheel_notches(&mut s.ctl.wheel, delta);
                if notches != 0 {
                    ctl(s, Action::Scroll { x, y, dy: -notches });
                }
            }
            true
        }
        _ => false,
    }
}

/// Send what the person did; end control when its session went away or restarted, or when an input failed.
pub(super) fn control_tick(s: &mut State) -> bool {
    let before = (s.ctl.on, s.ctl.say.acked, s.ctl.problem.clone());
    let here = s.shown.as_ref().map(|(_, d, l)| (d.clone(), l.session));
    if s.ctl.on && (here.is_none() || s.ctl.pending_for.as_ref().is_some_and(|p| Some(p) != here.as_ref())) {
        s.ctl.on = false;
        s.ctl.say.clear();
        s.ctl.problem = Some(W::BackToWatching.s().into());
    }
    if s.ctl.pending_for != here {
        s.ctl.say.release = false; // the session to hand back to is not the one on screen any more
    }
    if !s.ctl.on {
        s.ctl.pending.clear();
        // Nothing half done is carried into the next control (of this session or another): a part of a wheel
        // notch, half a character, a click waiting for its second press, a button still held down (its
        // release would be a click at the place it was pressed, on whatever is controlled by then).
        (s.ctl.wheel, s.ctl.high, s.ctl.clicked, s.ctl.hover) = (0, None, None, None);
        let_go(&mut s.ctl);
        s.ctl.press_on = None;
    }
    if s.ctl.on && s.ctl.pending_for != here {
        s.ctl.pending_for = here.clone();
    }
    if let Some((dir, session)) = s.ctl.pending_for.clone()
        && (s.ctl.on || s.ctl.outstanding.is_some() || s.ctl.say.release)
    {
        send_control(&dir, session, &mut s.ctl.pending, &mut s.ctl.outstanding, &mut s.ctl.seq, &mut s.ctl.problem, &mut s.ctl.say);
    }
    // The bar that says where input goes shows its time from when the guest confirmed the control, however
    // long that took.
    if s.ctl.on && s.ctl.say.acked && !before.1 {
        s.ctl.since = Some(Instant::now());
    }
    if s.ctl.on && s.ctl.problem.is_some() {
        // An input failed or got no answer: what came after it would land somewhere unexpected. Control is lost,
        // not handed back: the guest notices the silence.
        s.ctl.on = false;
        s.ctl.say.clear();
        s.ctl.pending.clear();
        let_go(&mut s.ctl);
    }
    before != (s.ctl.on, s.ctl.say.acked, s.ctl.problem.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_bracket_held_down_is_one_press() {
        let (down, repeat) = (LPARAM(1), LPARAM(0x4000_0001));
        assert_eq!(bracket(WM_KEYDOWN, WPARAM(0xDD), down, true), Some(true));
        assert_eq!(bracket(WM_KEYDOWN, WPARAM(0xDD), repeat, true), Some(false));
        assert_eq!(bracket(WM_SYSKEYDOWN, WPARAM(0xDD), repeat, true), Some(false));
        assert_eq!(bracket(WM_SYSKEYDOWN, WPARAM(0xDD), down, true), Some(true));
        assert_eq!(bracket(WM_KEYDOWN, WPARAM(0xDD), down, false), None);
        assert_eq!(bracket(WM_KEYDOWN, WPARAM(0xDC), down, true), None);
        assert_eq!(bracket(windows::Win32::UI::WindowsAndMessaging::WM_KEYUP, WPARAM(0xDD), LPARAM(0xC000_0001), true), None);
    }

    #[test]
    fn the_wheel_and_typed_characters_are_put_together() {
        // A notch at once; a precision touchpad's small steps add up; nothing is lost between them.
        let mut rest = 0;
        assert_eq!(wheel_notches(&mut rest, 120), 1);
        assert_eq!([30, 30, 30, 30, 30].map(|d| wheel_notches(&mut rest, d)), [0, 0, 0, 1, 0]);
        assert_eq!(rest, 30);
        assert_eq!(wheel_notches(&mut rest, -150), -1);
        assert_eq!(rest, 0);
        assert_eq!(wheel_notches(&mut rest, 1440), 10, "at most 10 at once");
        assert_eq!(rest, 240, "what was not sent is kept");
        assert_eq!((wheel_notches(&mut rest, 0), rest), (2, 0));
        assert_eq!((wheel_notches(&mut rest, -1440), rest), (-10, -240));
        rest = 0;
        // A double-click message is a second press only after a click of the same button that was passed on.
        let on = (RECT { left: 0, top: 0, right: 800, bottom: 500 }, [0, 0, 1920, 1200]);
        assert!(second_press(Some((Button::Left, on)), Button::Left, Some(on)) && second_press(Some((Button::Right, on)), Button::Right, Some(on)));
        assert!(!second_press(None, Button::Left, Some(on)) && !second_press(Some((Button::Left, on)), Button::Right, Some(on)));
        // The picture changed between the two presses (another part of the desktop, or another size of it):
        // the same place of the window is another place there, which had no first click.
        let other = (on.0, [1000, 600, 800, 500]);
        assert!(!second_press(Some((Button::Left, on)), Button::Left, Some(other)) && !second_press(Some((Button::Left, on)), Button::Left, None));
        let _ = rest;
        // A character by itself, an emoji in two halves, a lone half dropped, control characters not typed.
        let mut high = None;
        assert_eq!(typed(&mut high, 'a' as u16), Some('a'));
        assert_eq!(typed(&mut high, 0xD55C), Some('한'));
        let pair: Vec<u16> = "😀".encode_utf16().collect();
        assert_eq!((typed(&mut high, pair[0]), typed(&mut high, pair[1])), (None, Some('😀')));
        assert_eq!((typed(&mut high, pair[0]), typed(&mut high, 'b' as u16)), (None, Some('b')));
        assert_eq!(typed(&mut high, pair[1]), None, "a second half with no first");
        assert_eq!((typed(&mut high, 0x0D), typed(&mut high, 0x1B)), (None, None));
    }

    #[test]
    fn the_outline_of_a_dragged_window_goes_with_the_pointer() {
        let held = doppel_proto::Held { start: [100, 100, 800, 600], part: 2, limits: [1, 1, i32::MAX, i32::MAX], inset: [7, 0, 7, 7], from: [300, 110] };
        assert_eq!(outline(Some(held), (300, 110), (300, 110)), Some([107, 100, 893, 693]));
        assert_eq!(outline(Some(held), (300, 110), (350, 90)), Some([157, 80, 943, 673]));
        // Not told yet which window the drag holds (or it holds none): nothing is drawn.
        assert_eq!(outline(None, (300, 110), (350, 90)), None);
        assert!(outline(Some(doppel_proto::Held { from: [i32::MIN, 0], ..held }), (i32::MIN, 0), (i32::MAX, 0)).is_some());
        // The window of the drag before, told late: not drawn for a drag that began somewhere else.
        assert_eq!(outline(Some(held), (301, 110), (350, 90)), None);
    }

    #[test]
    fn a_drag_is_passed_on_while_it_is_made() {
        // Until the press has moved more than a few pixels it may be a click: nothing is passed on.
        assert_eq!(drag_part(None, false, (10, 10)), None);
        assert_eq!(drag_part(None, true, (10, 10)), Some(DragPart::Begin));
        // Then every new place, and no place twice.
        assert_eq!(drag_part(Some((10, 10)), true, (11, 10)), Some(DragPart::Move));
        assert_eq!(drag_part(Some((10, 10)), false, (10, 10)), None);
        // Back near where it began it is still that drag.
        assert_eq!(drag_part(Some((10, 10)), false, (3, 3)), Some(DragPart::Move));
    }

    #[test]
    fn the_pointer_has_sizing_arrows_where_the_guest_says_a_border_is() {
        let over = |x, y, part| Some(doppel_proto::Over { at: [x, y], part });
        // Left and right borders, top and bottom, the corners two by two; anything else is the arrow.
        let shapes: Vec<Shape> = (10..=17).map(Shape::of).collect();
        use Shape::*;
        assert_eq!(shapes, [WestEast, WestEast, NorthSouth, NorthwestSoutheast, NortheastSouthwest, NorthSouth, NortheastSouthwest, NorthwestSoutheast]);
        for part in [0, 1, 2, 8, 9, 18, 20, -1] {
            assert_eq!(Shape::of(part), Arrow, "{part}");
        }
        assert!(Arrow.cursor().is_none() && WestEast.cursor().is_some());
        // The guest's answer counts while the pointer is still near the point it is about.
        assert_eq!(pointer_shape(Some((500, 300)), over(500, 300, 11)), WestEast);
        assert_eq!(pointer_shape(Some((500, 308)), over(500, 300, 11)), WestEast);
        assert_eq!(pointer_shape(Some((500, 309)), over(500, 300, 11)), Arrow, "the pointer has gone on");
        assert_eq!(pointer_shape(Some((i32::MAX, 0)), over(i32::MIN, 0, 11)), Arrow);
        assert_eq!(pointer_shape(None, over(500, 300, 11)), Arrow, "not over the picture any more");
        assert_eq!(pointer_shape(Some((500, 300)), None), Arrow, "not answered yet");
        assert_eq!(pointer_shape(Some((500, 300)), over(500, 300, 2)), Arrow, "a title bar");
        // While the left button is held: the shape it went down with; with another button, the arrow.
        assert_eq!(pressed_shape(Button::Left, NorthSouth), NorthSouth);
        assert_eq!(pressed_shape(Button::Left, Arrow), Arrow);
        assert_eq!((pressed_shape(Button::Right, WestEast), pressed_shape(Button::Middle, WestEast)), (Arrow, Arrow));
        // Of the questions that wait to be sent, only the one about where the pointer is now.
        let mut pending = vec![];
        for a in [Action::Hover { x: 1, y: 1 }, Action::Hover { x: 2, y: 2 }, Action::Scroll { x: 2, y: 2, dy: 1 }, Action::Hover { x: 3, y: 3 }] {
            queue(&mut pending, a);
        }
        assert_eq!(pending, [Action::Scroll { x: 2, y: 2, dy: 1 }, Action::Hover { x: 3, y: 3 }]);
    }

    #[test]
    fn only_the_latest_place_of_a_drag_waits_to_be_sent() {
        let part = |part, to| Action::DragLive { from_x: 5, from_y: 5, to_x: to, to_y: 0, part };
        let mut pending = vec![];
        for a in [part(DragPart::Begin, 10), part(DragPart::Move, 11), part(DragPart::Move, 12), part(DragPart::Move, 13)] {
            queue(&mut pending, a);
        }
        // The begin is never dropped: without it the guest holds no window.
        assert_eq!(pending, [part(DragPart::Begin, 10), part(DragPart::Move, 13)]);
        // The end stands for a place before it that was not sent; then the drag is over.
        queue(&mut pending, part(DragPart::End, 14));
        assert_eq!(pending, [part(DragPart::Begin, 10), part(DragPart::End, 14)]);
        queue(&mut pending, part(DragPart::Begin, 20));
        queue(&mut pending, part(DragPart::End, 21));
        assert_eq!(pending.len(), 4, "an end and a begin are each sent");
        // Other input between is kept in its place, and typed characters still join.
        let mut pending = vec![part(DragPart::Move, 1)];
        for a in [Action::Key { keys: "esc".into() }, part(DragPart::Move, 2), Action::TypeText { text: "a".into() }, Action::TypeText { text: "b".into() }] {
            queue(&mut pending, a);
        }
        assert_eq!(pending, [part(DragPart::Move, 1), Action::Key { keys: "esc".into() }, part(DragPart::Move, 2), Action::TypeText { text: "ab".into() }]);
    }

    #[test]
    fn what_the_ime_commits_is_typed_whole_in_its_place_among_the_keys() {
        let t = |text: &str| Action::TypeText { text: text.into() };
        let mut pending = vec![];
        for a in [t("zq"), t("日本語です😀"), Action::Key { keys: "enter".into() }, t("글")] {
            queue(&mut pending, a);
        }
        assert_eq!(pending, [t("zq日本語です😀"), Action::Key { keys: "enter".into() }, t("글")]);
    }

    #[test]
    fn long_typed_text_goes_in_pieces_each_of_which_the_guest_takes() {
        let t = |text: &str| Action::TypeText { text: text.into() };
        // 1,400 Hangul committed at once (4,200 bytes, more than the inbox holds): 500, 500 and 400, in order.
        let mut pending = vec![];
        queue(&mut pending, t(&"가".repeat(700)));
        queue(&mut pending, t(&"나".repeat(700)));
        assert_eq!(pending, [t(&"가".repeat(500)), t(&("가".repeat(200) + &"나".repeat(300))), t(&"나".repeat(400))]);
        // An emoji (two UTF-16 units, one character) where a piece ends is not cut: it is the last of that piece.
        let mut pending = vec![];
        queue(&mut pending, t(&("a".repeat(499) + "😀" + "b")));
        assert_eq!(pending, [t(&("a".repeat(499) + "😀")), t("b")]);
        // A piece of the most that can be written goes to the guest: 500 of the widest characters, and of the ones
        // written longest (escaped).
        for c in ["😀", "\u{1}", "\""] {
            let actions = vec![t(&c.repeat(TEXT_PIECE))];
            let batch = doppel_proto::Control { seq: 1, session: 1, expires_ms: u64::MAX, actions, viewer: u64::MAX, hold: true, release: true, token: u64::MAX };
            assert!(doppel_proto::encode_control(&batch).is_ok(), "{c:?}");
        }
    }

    #[test]
    fn problems_are_said_in_korean() {
        // The texts as the guest (hold.rs, main.rs) and send_control give them.
        for en in [
            "another viewer is in control of this agent desktop; nothing was run",
            "your control of the agent desktop had ended (the viewer was not heard from for 5 s, or the session moved on); nothing was run. Take control again",
            "this viewer was given control already and did not send its token; nothing was run. That control ends by itself within 5 s: take control again then",
            "the agent is stopping this session; control was not taken",
            "input is run only from the viewer in control, with the token of its control; nothing was run. Take control first",
            "expired before it could run (the agent desktop was busy); nothing was done",
            "the viewer had already given up on it (the agent desktop was busy); nothing was run",
            "that input was meant for an earlier session; nothing was run",
            "this session's helper is from an older doppeldesk and cannot stop the agent while you are in control; control was not taken (start the session again with this version)",
            "the agent desktop did not give this viewer control",
            "some input got no answer",
            "an input too big to send was dropped",
        ] {
            let ko = problem_text(en);
            assert!(!ko.is_ascii() && !ko.contains("viewer") && !ko.contains("control"), "{en} -> {ko}");
        }
        // A write that failed may have failed after the batch was in the file (mailbox.rs write_in_place: write_all,
        // then sync_all): said as what may be so, with the system's words.
        assert_eq!(problem_text("could not write to the agent desktop's input file (ctl.json): 지정된 경로를 찾을 수 없습니다. (os error 3)"),
                   "입력 일부가 실행되지 않았을 수 있음, 화면을 확인하기: 지정된 경로를 찾을 수 없습니다. (os error 3)");
        // A batch the agent desktop stopped at one of its inputs: what ran of it is not known here (inputs before
        // it, a part of it), so it is said as what may be so, whichever input and whatever why.
        for p in ["input 2 of 4 failed, the rest skipped: the viewer had already given up on it (the agent desktop was busy)",
                  "input 1 of 3 failed, the rest skipped: the window did not answer"] {
            assert_eq!(problem_text(p), "입력 일부가 실행되지 않았을 수 있음, 화면을 확인하기", "{p}");
        }
        assert_eq!(problem_text("조작할 에이전트 화면이 아직 없음"), "조작할 에이전트 화면이 아직 없음");
        assert_eq!(problem_text("something new"), "something new");
    }

    #[test]
    fn done_answers_only_the_request_it_was_drawn_for() {
        let ask = |reason: &str, since_ms| doppel_proto::Hold { person: false, reason: Some(reason.into()), since_ms };
        let a = ask("sign in to the mail account", 1_000);
        assert!(done_answers(Some(&a), Some(&a.clone())));
        // Taken back, asked anew (another time or another thing), or a person in control meanwhile: not answered.
        assert!(!done_answers(Some(&a), None));
        assert!(!done_answers(Some(&a), Some(&ask("sign in to the mail account", 2_000))));
        assert!(!done_answers(Some(&a), Some(&ask("pay the invoice", 1_000))));
        assert!(!done_answers(Some(&a), Some(&doppel_proto::Hold { person: true, ..a.clone() })));
        // No request was shown, or a person's control was: no button to press.
        assert!(!done_answers(None, Some(&a)) && !done_answers(None, None));
        let held = doppel_proto::Hold { person: true, reason: None, since_ms: 1 };
        assert!(!done_answers(Some(&held), Some(&held.clone())));
    }
}
