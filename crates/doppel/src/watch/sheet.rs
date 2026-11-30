//! What the settings sheet does: the backdrop chosen (from a tile, or a file the person is asked for), the camera
//! switched, and the window's caption colour and icons that go with the backdrop.

use super::*;

/// The title bar's colour (Windows 11; an older one keeps its own): the window's dark grey, tinted as the
/// window is when it has a backdrop.
pub(super) fn caption(hwnd: HWND, wall: &Wall) {
    let top = match (&wall.tint, wall.colour) {
        // The tint's top line, as one colour (it has the window's colour in it already).
        (Some(t), _) if t.w > 0 && t.bgra.len() >= t.w as usize * 4 => {
            let sum = t.bgra[..t.w as usize * 4].as_chunks::<4>().0.iter().fold([0u32; 3], |s, p| [s[0] + p[2] as u32, s[1] + p[1] as u32, s[2] + p[0] as u32]);
            Some(((sum[0] / t.w as u32) as u8, (sum[1] / t.w as u32) as u8, (sum[2] / t.w as u32) as u8))
        }
        (None, Some(c)) => Some(back::tinted(look::WIN, c)),
        _ => None,
    };
    let title = (0x20, 0x20, 0x22);
    let (r, g, b) = top.map_or(title, |t| look::mix(title, t, 0.4));
    let value = r as u32 | (g as u32) << 8 | (b as u32) << 16; // 0x00bbggrr
    let _ = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &value as *const _ as _, size_of_val(&value) as u32) };
}

/// The window's icons: Pel's face, as large as the taskbar and the title bar show it on the screen the window
/// is on (again when it comes to a screen of another scale). The ones it had are given back to Windows.
pub(super) fn set_icons(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            if let Some(icon) = crate::tray::face_icon(GetSystemMetricsForDpi(metric, dpi)) {
                let old = SendMessageW(hwnd, WM_SETICON, Some(WPARAM(which as usize)), Some(LPARAM(icon.0 as isize)));
                if old.0 != 0 {
                    let _ = DestroyIcon(HICON(old.0 as _));
                }
            }
        }
    }
}

/// What the note under the backdrops says of the one that is chosen.
pub(super) fn note_of(b: &Backdrop) -> &'static str {
    match b {
        Backdrop::Auto => W::NoteAuto.s(),
        Backdrop::Pel => W::NotePel.s(),
        Backdrop::Builtin(_) => W::NoteBuiltin.s(),
        Backdrop::File(_) => W::NoteFile.s(),
        Backdrop::Colour(_) => W::NoteColour.s(),
        Backdrop::None => W::NoteNone.s(),
    }
}

/// A dialog of Windows to ask the person with, once the window's state is not in use: for a picture, or
/// for another colour than this one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Want {
    File,
    Colour(Rgb),
}

/// Ask the person (the dialog runs until it is answered; the window goes on being drawn meanwhile). None:
/// they chose nothing.
pub(super) fn ask_person(hwnd: HWND, want: Want) -> Option<Backdrop> {
    use windows::Win32::Foundation::COLORREF;
    use windows::Win32::UI::Controls::Dialogs::{
        CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    match want {
        Want::File => {
            let mut file = [0u16; 1024];
            let filter: Vec<u16> = format!("{}\0*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.tif;*.tiff;*.webp;*.heic\0{}\0*.*\0\0", W::FilterPictures.s(), W::FilterAll.s()).encode_utf16().collect();
            let mut asked = OPENFILENAMEW {
                lStructSize: size_of::<OPENFILENAMEW>() as u32,
                hwndOwner: hwnd,
                lpstrFilter: windows::core::PCWSTR(filter.as_ptr()),
                lpstrFile: windows::core::PWSTR(file.as_mut_ptr()),
                nMaxFile: file.len() as u32,
                Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
                ..Default::default()
            };
            if !unsafe { GetOpenFileNameW(&mut asked) }.as_bool() {
                return None;
            }
            let len = file.iter().position(|c| *c == 0)?;
            let path: std::ffi::OsString = std::os::windows::ffi::OsStringExt::from_wide(&file[..len]);
            (len > 0 && len <= set::PATH_MAX).then(|| Backdrop::File(PathBuf::from(path)))
        }
        Want::Colour((r, g, b)) => {
            let mut own = [COLORREF(0x00ff_ffff); 16];
            let mut asked = CHOOSECOLORW {
                lStructSize: size_of::<CHOOSECOLORW>() as u32,
                hwndOwner: hwnd,
                rgbResult: COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16),
                lpCustColors: own.as_mut_ptr(),
                Flags: CC_RGBINIT | CC_FULLOPEN,
                ..Default::default()
            };
            let c = unsafe { ChooseColorW(&mut asked) }.as_bool().then_some(asked.rgbResult.0)?;
            Some(Backdrop::Colour((c as u8, (c >> 8) as u8, (c >> 16) as u8)))
        }
    }
}

/// The backdrop is `b` from now on: kept for the next time, and drawn.
pub(super) fn choose(s: &mut State, hwnd: HWND, b: Backdrop) {
    if let Backdrop::Colour(c) = b {
        s.plain = c;
    }
    set::set_backdrop(&b);
    // The one before stays under it while it comes; the ring goes from that one's tile to this one's.
    let now = Instant::now();
    let before = std::mem::replace(&mut s.wall, wall_of(&s.wic, &b));
    s.mv.walled.set(s.wall.shows(), now, true);
    s.mv.wall = before.shows().then_some((before, now));
    if tile_of(&b) != tile_of(&s.backdrop) {
        s.mv.chose = Some((tile_of(&s.backdrop), now));
    }
    caption(hwnd, &s.wall);
    if let (Some(tiles), Backdrop::File(_)) = (s.sheet.as_mut(), &b) {
        *tiles = tiles_of(&s.wic, &b);
    }
    s.backdrop = b;
}

/// What a press on tile `i` of the settings sheet chooses: the wallpaper, one of Windows' pictures (when this
/// PC has it), a file or another colour (asked for with a dialog, `State::want`), the colour, or nothing.
pub(super) fn pick(s: &mut State, hwnd: HWND, i: usize) {
    let b = match i {
        0 => Backdrop::Auto,
        1 => Backdrop::Pel,
        2..=4 if s.sheet.as_ref().is_some_and(|tiles| tiles[i].is_some()) => Backdrop::Builtin(i - 2),
        5 => {
            s.want = Some(Want::File);
            return;
        }
        6 if matches!(s.backdrop, Backdrop::Colour(_)) => {
            s.want = Some(Want::Colour(s.plain));
            return;
        }
        6 => Backdrop::Colour(s.plain),
        7 => Backdrop::None,
        _ => return,
    };
    choose(s, hwnd, b);
}

/// The window in front on the agent desktop, and the camera's measure (`unit`), for a camera that is told
/// to go in by the person.
pub(super) fn front_unit(s: &State, hwnd: HWND) -> (Option<(u64, cam::Part)>, f64) {
    match (&s.shown, &s.frame) {
        (Some((_, _, l)), Some(f)) => (cam::front(&l.windows).map(|w| (w.id, cam::part_of(w.rect))), unit(hwnd, desk_size(l, f))),
        _ => (None, 0.0),
    }
}

/// The camera follows the agent by itself, or not: kept for the next time. Turned on, it goes in on the
/// window in front (unless the person has zoomed in themselves); turned off, out to all of the desktop.
pub(super) fn set_camera(s: &mut State, hwnd: HWND, on: bool) {
    let now = Instant::now();
    s.camera = on;
    s.mv.follows.set(on, now, true);
    set::set_camera(on);
    s.cam.set_follow(on, now);
    if on && s.cam.zoom(now) <= cam::ZOOMED {
        let (front, unit) = front_unit(s, hwnd);
        s.cam.toggle(front, unit, now);
    }
}
