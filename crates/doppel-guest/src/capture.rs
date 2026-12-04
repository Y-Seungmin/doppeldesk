//! Screen capture encoded as JPEG with WIC, which ships with Windows. In Windows Sandbox: GDI BitBlt of the whole
//! primary screen. On the hidden desktop nothing is composed on screen, so each window is drawn with PrintWindow
//! and stacked back to front.

use std::path::Path;
use std::time::{Duration, Instant};

use doppel_proto::{WINDOWS_MAX, WinKind, WinRect, clamp_rect};
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACKNESS, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateDIBSection, CreateSolidBrush, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
    DrawTextW, FillRect, GdiFlush, GetDC, GetDIBits, SetBkMode, SetTextColor, TRANSPARENT,
    HALFTONE, HBITMAP, HDC, HGDIOBJ, PatBlt, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, IsIconic, WS_EX_LAYERED};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR,
    IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::StructuredStorage::PROPBAG2;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
use windows::core::{Interface, PCWSTR, w};

pub struct Shot {
    pub width: u32,
    pub height: u32,
    /// Screen pixels the image covers before scaling (the region, or the whole screen).
    pub source: (u32, u32),
    pub bytes: u64,
    pub t_capture_ms: u128,
    pub t_encode_ms: u128,
}

/// Primary screen as top-down BGRA.
fn grab() -> windows::core::Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let blit = BitBlt(mem, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY | CAPTUREBLT);
        SelectObject(mem, old);
        let pixels = read_bitmap(mem, bmp, w, h);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        blit?;
        Ok((w as u32, h as u32, pixels?))
    }
}

/// The hidden desktop: a plain background, then every visible window back to front, each drawn by PrintWindow.
/// PW_RENDERFULLCONTENT (2) is needed for Chromium and other DirectComposition windows, which are black otherwise.
/// A DPI-unaware window prints at its unscaled size, so that picture is stretched to the window's real size.
/// A window PrintWindow cannot draw at all (an overlay without a GDI surface) comes back entirely black and is
/// left out. The system's input indicator is never drawn (`not_pictured`).
///
/// `for_viewers`: the pictures the viewer loop takes one after another. Only there a window that came out black
/// is not drawn again for a while (`still_blank`). A picture the agent asked for, or one `wait_for` compares,
/// draws every window every time: a window that was black a moment ago may be moving now.
///
/// With the picture: the windows that were drawn into it, front to back, each where it was drawn (`Live::windows`).
/// Taken here and not from a listing of its own, which could differ from the picture: a window left out as
/// black, a class that is not pictured, a window nothing can be seen of.
fn grab_windows(for_viewers: bool) -> windows::core::Result<Pictured> {
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    // Nothing here is shared with another thread: a window that hangs in PrintWindow holds up this picture only.
    KEPT.with_borrow_mut(|Kept { canvas, scratch, blank, silent, unpictured }| unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let system_dpi = GetDpiForSystem();
        let no_surface = || windows::core::Error::new(windows::Win32::Foundation::E_FAIL, format!("no drawing surface of {w}x{h}"));
        let canvas = Surface::fit(canvas, w, h, true).ok_or_else(no_surface)?;
        let windows = crate::windows_list::visible(false);
        blank.retain(|b| windows.iter().any(|h| h.0 as usize == b.0));
        silent.retain(|s| windows.iter().any(|h| h.0 as usize == s.0));
        unpictured.clear();
        // What will be drawn, front to back: the window, its rectangle, the visible frame inside it (the window
        // rect includes the invisible resize border; only the frame is copied), and whether it hides what is
        // behind it (a layered window may be see-through).
        let mut plan = Vec::new();
        let mut kinds = Vec::new();
        for hwnd in windows {
            let Some((r, f, solid, kind)) = framed(hwnd, true) else { continue };
            let rect = [r.left, r.top, r.right, r.bottom];
            forget_moved(blank, hwnd.0 as usize, rect);
            let seen = blank.iter().find(|b| b.0 == hwnd.0 as usize);
            if for_viewers && still_blank(seen.map(|b| (b.1, b.2.elapsed())), rect) {
                continue;
            }
            plan.push((hwnd, r, f, solid));
            kinds.push(kind);
        }
        let on_screen = |f: &RECT| [f.left.max(0), f.top.max(0), f.right.min(w), f.bottom.min(h)];
        let frames: Vec<[i32; 4]> = plan.iter().map(|(_, _, f, _)| on_screen(f)).collect();
        let mut behind = hidden_behind(&plan.iter().zip(&frames).map(|((_, _, _, solid), frame)| (*frame, *solid)).collect::<Vec<_>>());
        // Windows that came out black in this picture, or could not be printed: not asked a second time in it.
        let mut black_now = vec![false; plan.len()];
        // The threads found not answering in this picture: a program with several windows is waited for once.
        let mut deaf: Vec<u32> = Vec::new();
        // The windows that got onto the canvas (the last time it was composed).
        let mut drawn = vec![false; plan.len()];
        // Twice at most: when a window counted on to hide others did not get onto the canvas, once more with
        // every window drawn.
        loop {
            let brush = CreateSolidBrush(COLORREF(0x0030_2a24)); // BGR: a dark slate background
            FillRect(canvas.dc, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
            let _ = DeleteObject(brush.into());
            let mut let_down = false;
            drawn.fill(false);
            for (i, (hwnd, r, f, solid)) in plan.iter().enumerate().rev() {
                if behind[i] || black_now[i] {
                    continue;
                }
                let (id, rect) = (hwnd.0 as usize, [r.left, r.top, r.right, r.bottom]);
                let (ww, wh) = (r.right - r.left, r.bottom - r.top);
                // A DPI-unaware window prints at its unscaled size; that picture is stretched to the frame.
                let window_dpi = GetDpiForWindow(*hwnd);
                let k = if window_dpi > 0 && window_dpi != system_dpi { window_dpi as f64 / system_dpi as f64 } else { 1.0 };
                let (fw, fh) = (f.right - f.left, f.bottom - f.top);
                // Missing from the canvas matters only when a window left out lies behind this one.
                let hides = *solid && hides_some(i, &frames, &behind);
                // One surface for every window. The window's own size of it is wiped first: a window that draws
                // nothing must read as black, and nothing is copied from outside that part (`copy_from`), so
                // nothing of the window before can get into this one.
                let Some(win) = Surface::fit(scratch, ww, wh, false) else {
                    let_down |= hides;
                    continue;
                };
                // PrintWindow waits for the window to draw itself, as long as it takes: one that hangs held up the
                // whole picture (measured 2026-11-28: 14.9 s for a window that hung 15 s). So its program is asked
                // first whether it takes messages, and a window that does not is drawn as a grey box with its
                // title (after the words, which a long title must not push out of the box), where it is: it still covers what is behind it, and the agent sees which window it is.
                let thread = windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(*hwnd, None);
                let heard = if deaf.contains(&thread) || still_silent(silent.iter().find(|s| s.0 == id).map(|s| s.1.elapsed())) {
                    false
                } else {
                    let heard = crate::ui_tree::answers_all_within(*hwnd, SILENT_MS);
                    silent.retain(|s| s.0 != id);
                    if !heard {
                        silent.push((id, Instant::now()));
                        deaf.push(thread);
                    }
                    heard
                };
                if !heard {
                    let place = RECT { left: f.left, top: f.top, right: f.right, bottom: f.bottom };
                    let grey = CreateSolidBrush(COLORREF(0x0080_8080));
                    let filled = FillRect(canvas.dc, &place, grey) != 0;
                    let _ = DeleteObject(grey.into());
                    // The title only on its box: without the box the window is not on the canvas (`drawn`), and
                    // its words alone would show a window that the viewers are not told of.
                    if filled {
                        let mut words: Vec<u16> = format!("(not responding) {}", crate::windows_list::title_of(*hwnd)).encode_utf16().collect();
                        SetBkMode(canvas.dc, TRANSPARENT);
                        SetTextColor(canvas.dc, COLORREF(0x00FF_FFFF));
                        let mut at = place;
                        DrawTextW(canvas.dc, &mut words, &mut at, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
                    }
                    drawn[i] = filled; // the box is what covers the windows behind
                    if !unpictured.contains(&id) {
                        unpictured.push(id);
                    }
                    let_down |= hides && !filled;
                    continue;
                }
                let _ = PatBlt(win.dc, 0, 0, ww, wh, BLACKNESS);
                let printed = PrintWindow(*hwnd, win.dc, PW_RENDERFULLCONTENT).as_bool();
                let black = win.all_black(ww, wh);
                black_now[i] = !printed;
                blank.retain(|b| b.0 != id);
                if !printed || black {
                    unpictured.push(id);
                }
                if printed && black {
                    black_now[i] = true;
                    if for_viewers {
                        blank.push((id, rect, Instant::now()));
                    }
                }
                let copied = printed && !black && match copy_from((f.left - r.left, f.top - r.top), (fw, fh), k, (ww, wh)) {
                    // Nothing of the window's picture to copy (a part that scales to no pixel at all): not drawn.
                    None => false,
                    Some([x, y, cw, ch]) if (cw, ch) == (fw, fh) => BitBlt(canvas.dc, f.left, f.top, fw, fh, Some(win.dc), x, y, SRCCOPY).is_ok(),
                    Some([x, y, cw, ch]) => StretchBlt(canvas.dc, f.left, f.top, fw, fh, Some(win.dc), x, y, cw, ch, SRCCOPY).as_bool(),
                };
                drawn[i] = copied;
                let_down |= hides && !copied;
            }
            if !let_down {
                break;
            }
            behind.fill(false);
        }
        // In the picture: on the canvas, and not wholly under windows in front that are on it too (when the
        // canvas was composed a second time every window was drawn, also those nothing can be seen of). Every
        // window on the canvas covers its frame there, layered or not: its picture, or the grey box, is copied
        // over what was drawn before.
        let under = hidden_behind(&frames.iter().zip(&drawn).map(|(frame, drawn)| (*frame, *drawn)).collect::<Vec<_>>());
        let shows = plan.iter().zip(&kinds).zip(drawn.iter().zip(&under)).filter(|(_, (drawn, under))| **drawn && !**under);
        let told = shows.filter_map(|(((hwnd, _, f, _), kind), _)| told(*hwnd, f, *kind, (w, h)));
        Ok((w as u32, h as u32, canvas.pixels().to_vec(), told.take(WINDOWS_MAX).collect()))
    })
}

/// A picture of the agent desktop (width, height, top-down BGRA) and the windows in it (`Live::windows`).
pub type Pictured = (u32, u32, Vec<u8>, Vec<WinRect>);

/// A window as it goes into a picture: its rectangle, the frame that shows inside it (the rectangle includes
/// the invisible resize border), whether it hides what is behind it (a layered window may be see-through), and
/// its kind. None for one that is not in pictures: minimized, without a size, or, in a picture composed of the
/// hidden desktop's windows (`composed`), of a class left out of it (`not_pictured`).
unsafe fn framed(hwnd: HWND, composed: bool) -> Option<(RECT, RECT, bool, WinKind)> {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_err() || r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        if composed && not_pictured(&class) {
            return None;
        }
        let mut f = r;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut f as *mut _ as _, size_of::<RECT>() as u32);
        // Only what lies inside the window's rectangle can be copied from its picture: a frame reported
        // outside it would be counted as covered where nothing is drawn.
        let f = RECT { left: f.left.max(r.left), top: f.top.max(r.top), right: f.right.min(r.right), bottom: f.bottom.min(r.bottom) };
        if f.right <= f.left || f.bottom <= f.top {
            return None;
        }
        let solid = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 == 0;
        Some((r, f, solid, WinKind::of_class(&class)))
    }
}

/// A window as the viewers are told of it: the part of its frame `f` that is on the screen (`screen`: its width
/// and height). None when none of it is.
fn told(hwnd: HWND, f: &RECT, kind: WinKind, screen: (i32, i32)) -> Option<WinRect> {
    let [x, y, w, h] = clamp_rect([f.left, f.top, f.right.saturating_sub(f.left), f.bottom.saturating_sub(f.top)], [0, 0, screen.0, screen.1])?;
    Some(WinRect { rect: [x, y, x + w, y + h], id: hwnd.0 as usize as u64, kind })
}

/// The windows on a screen that is copied as it is (Windows Sandbox), front to back: every shown window with a
/// frame on the screen, the shell's own among them (its desktop and taskbar). `screen`: the size of the picture
/// they are told with (the screen as it was when that was taken).
fn shown_windows(screen: (i32, i32)) -> Vec<WinRect> {
    let all = crate::windows_list::visible(false).into_iter();
    all.filter_map(|hwnd| unsafe { framed(hwnd, false) }.and_then(|(_, f, _, kind)| told(hwnd, &f, kind, screen))).take(WINDOWS_MAX).collect()
}

/// The part (x, y, w, h) of a top-down BGRA picture `w` pixels wide. The part must lie inside the picture.
pub fn cut(buf: &[u8], w: u32, [x, y, cw, ch]: [i32; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity((cw * ch * 4) as usize);
    for row in y..y + ch {
        let start = ((row as u32 * w + x as u32) * 4) as usize;
        out.extend_from_slice(&buf[start..start + (cw * 4) as usize]);
    }
    out
}

/// Whether the rectangle `r` (left, top, right, bottom) lies wholly inside the union of `covers`. An empty `r` does.
fn covered(r: [i32; 4], covers: &[[i32; 4]]) -> bool {
    if r[0] >= r[2] || r[1] >= r[3] {
        return true;
    }
    let Some(i) = covers.iter().position(|c| c[0] < r[2] && r[0] < c[2] && c[1] < r[3] && r[1] < c[3]) else { return false };
    let (c, rest) = (covers[i], &covers[i + 1..]);
    // What of `r` sticks out of `c` on each side; the covers before `c` did not touch `r` at all.
    [[r[0], r[1], r[2], c[1].min(r[3])], [r[0], c[3].max(r[1]), r[2], r[3]],
     [r[0], c[1].max(r[1]), c[0].min(r[2]), c[3].min(r[3])], [c[2].max(r[0]), c[1].max(r[1]), r[2], c[3].min(r[3])]]
        .into_iter()
        .all(|part| covered(part, rest))
}

/// The part of a window's picture (`pic`: its width and height) copied onto the canvas for its frame: the frame's
/// place in the window (`offset`) and size, in the window's own pixels (times `k`, the window's DPI over the
/// system's), as x, y, width, height, and cut to the picture. None when nothing of the picture is left: then
/// nothing would be drawn, and the window must not count as drawn.
fn copy_from(offset: (i32, i32), size: (i32, i32), k: f64, pic: (i32, i32)) -> Option<[i32; 4]> {
    let s = |v: i32| (v as f64 * k).round() as i32;
    let (x0, y0) = (s(offset.0).max(0), s(offset.1).max(0));
    let (x1, y1) = (s(offset.0).saturating_add(s(size.0)).min(pic.0), s(offset.1).saturating_add(s(size.1)).min(pic.1));
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// A window that is no longer where it came out black is forgotten at once, also when it is not drawn this time
/// (hidden behind another): back in its old place within the second it would be left out on that old word.
fn forget_moved(blank: &mut Vec<(usize, [i32; 4], Instant)>, id: usize, rect: [i32; 4]) {
    blank.retain(|b| b.0 != id || b.1 == rect);
}

/// Whether window `i` (front to back) has a window behind it that was left out as hidden and that its frame
/// touches: only then does it matter to the others whether `i` got onto the canvas.
fn hides_some(i: usize, frames: &[[i32; 4]], behind: &[bool]) -> bool {
    let a = frames[i];
    frames.iter().zip(behind).skip(i + 1).any(|(b, hidden)| *hidden && a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3])
}

/// For windows front to back, each with the part of its frame that is on the screen and whether it hides what is
/// behind it: which of them nothing can be seen of, because solid windows in front cover all of it. Those are not
/// drawn: drawing a window costs 16 to 27 ms whether or not a pixel of it ends up in the picture.
fn hidden_behind(windows: &[([i32; 4], bool)]) -> Vec<bool> {
    let mut covers: Vec<[i32; 4]> = Vec::new();
    windows
        .iter()
        .map(|(frame, solid)| {
            let hidden = covered(*frame, &covers);
            if *solid && !hidden {
                covers.push(*frame);
            }
            hidden
        })
        .collect()
}

/// A 32-bit top-down bitmap GDI draws into (`dc`) and this process reads straight from memory (`pixels`): no
/// copy through GetDIBits. Kept between pictures (`SURFACES`): making and freeing a screen-sized bitmap and one
/// per window, and copying each window's pixels out to see whether it is black, was a fifth of a capture.
struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}

/// What a thread that takes pictures keeps between them.
#[derive(Default)]
struct Kept {
    /// The screen's canvas.
    canvas: Option<Surface>,
    /// The surface windows are drawn on, one after another.
    scratch: Option<Surface>,
    /// Windows that came out all black in a picture for the viewers: the window, its rectangle then, and when.
    blank: Vec<(usize, [i32; 4], Instant)>,
    /// Windows whose program did not answer when last asked, and when that was.
    silent: Vec<(usize, Instant)>,
    /// The windows of the last picture that have no picture of their own in it: drawn as a grey box (their program
    /// did not answer) or left out as all black (`no_picture_of`).
    unpictured: Vec<usize>,
}

thread_local! {
    static KEPT: std::cell::RefCell<Kept> = std::cell::RefCell::new(Kept::default());
}

/// The most pixels a surface may have.
const SURFACE_MAX: i64 = 16_384 * 16_384;

impl Surface {
    unsafe fn new(w: i32, h: i32) -> Option<Surface> {
        if w <= 0 || h <= 0 || (w as i64) * (h as i64) > SURFACE_MAX {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // negative = top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp.into());
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None); // asked for after HALFTONE (SetStretchBltMode's documentation)
            Some(Surface { dc, bmp, old, bits: bits.cast(), w, h })
        }
    }

    /// The sizes to try for a surface that must hold w x h when the one before was `old`: first one that holds
    /// both, so two windows drawn in turn do not make it anew each time, when that stays under the size limit;
    /// then just what was asked for (a very wide and a very tall window, or no memory for the larger one).
    fn sizes(w: i32, h: i32, old: Option<(i32, i32)>, exact: bool) -> Vec<(i32, i32)> {
        let both = old.filter(|_| !exact).map(|(ow, oh)| (w.max(ow), h.max(oh)));
        both.into_iter().filter(|&(bw, bh)| (bw, bh) != (w, h) && (bw as i64) * (bh as i64) <= SURFACE_MAX).chain([(w, h)]).collect()
    }

    /// The surface in `slot`, made anew when it does not fit: `exact`ly w x h, or at least that large.
    unsafe fn fit(slot: &mut Option<Surface>, w: i32, h: i32, exact: bool) -> Option<&Surface> {
        let fits = |s: &Surface| if exact { (s.w, s.h) == (w, h) } else { s.w >= w && s.h >= h };
        if !slot.as_ref().is_some_and(fits) {
            let sizes = Surface::sizes(w, h, slot.as_ref().map(|s| (s.w, s.h)), exact);
            *slot = None; // free the old one first
            *slot = sizes.into_iter().find_map(|(w, h)| unsafe { Surface::new(w, h) });
        }
        slot.as_ref()
    }

    /// Everything drawn so far, as top-down BGRA rows of the whole surface.
    fn pixels(&self) -> &[u8] {
        unsafe {
            let _ = GdiFlush(); // GDI may still hold drawing back
            std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4)
        }
    }

    /// Whether the top-left w x h of the surface is all black (alpha does not count).
    fn all_black(&self, w: i32, h: i32) -> bool {
        let (w, h) = (w.clamp(0, self.w) as usize, h.clamp(0, self.h) as usize);
        self.pixels().chunks_exact(self.w as usize * 4).take(h).all(|row| row[..w * 4].as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]))
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Window classes that are not part of the picture: the input indicator Windows puts in the corner of a desktop
/// that has no taskbar (a black 63 x 63 box with the input mode in it, "한" or "A", and an overlay over it). It
/// says nothing about the agent's typing, which does not go through the input method, it sat in the corner of
/// every picture, and drawing the two cost 4 and 16 ms of every frame (measured 2026-11-27).
fn not_pictured(class: &str) -> bool {
    matches!(class, "UAC Input Indicator" | "UAC_InputIndicatorOverlayWnd")
}

/// How long a window that came out all black is not drawn again in the viewers' pictures. Drawing it costs as
/// much as any window, every frame, for nothing.
const BLANK_FOR: Duration = Duration::from_secs(1);

/// How long a window's program has to answer before a picture goes on without it, and for how long it is then
/// not asked again (each picture would wait that long anew: the viewers get several a second).
const SILENT_MS: u32 = 200;
const SILENT_FOR: Duration = Duration::from_secs(1);

/// Whether a window is taken as still not answering without asking it: it did not answer `ago`, less than
/// `SILENT_FOR`. Never for longer: a window that answers again is drawn within that time.
fn still_silent(ago: Option<Duration>) -> bool {
    ago.is_some_and(|ago| ago < SILENT_FOR)
}

/// Whether a window is left out without drawing it: it came out all black less than `BLANK_FOR` ago, in the same
/// place and size. Never for longer: a window that starts to show something is back within that time, and at
/// once when it moves or changes size.
fn still_blank(seen: Option<([i32; 4], Duration)>, rect: [i32; 4]) -> bool {
    seen.is_some_and(|(then, ago)| then == rect && ago < BLANK_FOR)
}

/// A w x h bitmap (not selected into `dc`) as top-down BGRA.
unsafe fn read_bitmap(dc: HDC, bmp: HBITMAP, w: i32, h: i32) -> windows::core::Result<Vec<u8>> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // negative = top-down rows
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let size = (w > 0 && h > 0).then(|| (w as usize).checked_mul(h as usize)?.checked_mul(4)).flatten();
    let Some(size) = size else { return Err(windows::core::Error::new(windows::Win32::Foundation::E_INVALIDARG, format!("bad bitmap size {w}x{h}"))) };
    let mut buf = vec![0u8; size];
    let rows = unsafe { GetDIBits(dc, bmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) };
    if rows != h {
        return Err(windows::core::Error::from_thread());
    }
    Ok(buf)
}

/// Capture, optionally downscale, and write a JPEG to `path`. COM must be initialised on this thread.
/// The whole agent desktop as top-down BGRA. `hidden`: composed from PrintWindow instead of copied from the screen.
pub fn grab_screen(hidden: bool) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    if hidden { grab_windows(false).map(|(w, h, px, _)| (w, h, px)) } else { grab() }
}

/// Whether window `hwnd` (its handle as a number) has no picture of its own in the last picture of the hidden
/// desktop taken on this thread: it was drawn as a grey box (its program did not answer) or left out as all black.
pub fn no_picture_of(hwnd: usize) -> bool {
    KEPT.with_borrow(|k| k.unpictured.contains(&hwnd))
}

/// `grab_screen` for the viewer loop's stream of pictures (see `grab_windows`).
pub fn grab_screen_for_viewers(hidden: bool) -> windows::core::Result<Pictured> {
    if hidden { grab_windows(true) } else { grab().map(|(w, h, px)| (w, h, px, shown_windows((w as i32, h as i32)))) }
}

/// A part of the screen to return: the rectangle (x, y, w, h, screen pixels) and, when clamping changed it, the one
/// asked for.
pub struct Crop {
    pub rect: [i32; 4],
    pub asked: Option<[i32; 4]>,
}

/// The rectangle a screenshot returns for `region` (screen pixels, or relative to `window`'s top-left) and/or
/// `window`, clamped to the screen and the window. None: the whole screen. Errors: a region with no width or height,
/// one wholly outside, a window that is not found, minimized or hidden.
pub fn crop_for(region: Option<[i32; 4]>, window: Option<&str>) -> Result<Option<Crop>, String> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsWindowVisible};
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let window_rect = if let Some(t) = window {
        // A window titled exactly that but not shown: say so, rather than "not found" or a window whose title only
        // contains the words (which `window action=restore` with this title would pick too).
        let hidden = crate::windows_list::hidden_exact(t);
        let h = match crate::windows_list::find(t) {
            Ok(h) => h,
            Err(_) if hidden => return Err(format!("nothing captured: the window titled {t:?} is hidden (not shown on the agent desktop)")),
            Err(e) => return Err(e),
        };
        let other = crate::windows_list::title_of(h);
        if hidden && other.to_lowercase() != t.to_lowercase() {
            let how = if unsafe { IsIconic(h).as_bool() } {
                "it is minimized: window action=restore with its whole title first"
            } else {
                "pass its whole title to capture it"
            };
            return Err(format!(
                "nothing captured: the window titled {t:?} is hidden (not shown on the agent desktop); {other:?} only contains \
                 those words: {how}"
            ));
        }
        if unsafe { IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() } {
            return Err(format!("nothing captured: the window {t:?} is minimized or hidden (window action=restore first)"));
        }
        let mut r = RECT::default();
        unsafe { GetWindowRect(h, &mut r) }.map_err(|e| e.to_string())?;
        Some([r.left, r.top, r.right, r.bottom])
    } else {
        None
    };
    crop_rect(region, window_rect, (sw, sh))
}

fn crop_rect(region: Option<[i32; 4]>, window: Option<[i32; 4]>, (sw, sh): (i32, i32)) -> Result<Option<Crop>, String> {
    let [left, top, right, bottom] = window.unwrap_or([0, 0, sw, sh]);
    let bound = [left.max(0), top.max(0), right.min(sw), bottom.min(sh)];
    let asked = match region {
        Some([x, y, w, h]) => {
            if w <= 0 || h <= 0 {
                return Err(format!("nothing captured: the region needs a positive width and height (got {w}x{h})"));
            }
            let (x, y) = (x.saturating_add(left), y.saturating_add(top));
            [x, y, w, h]
        }
        None if window.is_some() => [bound[0], bound[1], bound[2] - bound[0], bound[3] - bound[1]],
        None => return Ok(None),
    };
    let Some(rect) = clamp_rect(asked, bound) else {
        let [x, y, w, h] = asked;
        let what = if window.is_some() { "the window" } else { "the screen" };
        return Err(format!("nothing captured: the region {x},{y},{w},{h} is wholly outside {what}"));
    };
    Ok(Some(Crop { rect, asked: (rect != asked && region.is_some()).then_some(asked) }))
}


/// `hidden`: compose from PrintWindow (hidden desktop) instead of copying the screen (Windows Sandbox). `crop`: only
/// that rectangle of it (already clamped, see `crop_for`).
pub fn screenshot_jpeg(path: &Path, scale: f64, quality: u8, hidden: bool, crop: Option<[i32; 4]>) -> windows::core::Result<Shot> {
    let t0 = Instant::now();
    let (w, h, buf) = grab_screen(hidden)?;
    let (w, h, buf) = match crop {
        Some([x, y, cw, ch]) if x >= 0 && y >= 0 && cw > 0 && ch > 0 && (x + cw) as u32 <= w && (y + ch) as u32 <= h => {
            (cw as u32, ch as u32, cut(&buf, w, [x, y, cw, ch]))
        }
        // The screen changed size between checking the region and capturing it: no picture rather than the wrong one.
        Some([x, y, cw, ch]) => {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                format!("nothing captured: the screen is now {w}x{h}, the region {x},{y},{cw},{ch} no longer fits; ask again"),
            ));
        }
        None => (w, h, buf),
    };
    let t_capture_ms = t0.elapsed().as_millis();
    let (ow, oh) = if scale < 1.0 { (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1)) } else { (w, h) };
    let bytes = encode_jpeg(path, w, h, &buf, (ow, oh), quality)?;
    Ok(Shot { width: ow, height: oh, source: (w, h), bytes, t_capture_ms, t_encode_ms: t0.elapsed().as_millis() - t_capture_ms })
}

/// A top-down BGRA picture as a JPEG file of `out` size (scaled down with Fant if smaller). Returns its size in bytes.
pub fn encode_jpeg(path: &Path, w: u32, h: u32, buf: &[u8], out: (u32, u32), quality: u8) -> windows::core::Result<u64> {
    thread_local! {
        /// Made once for each thread that encodes, not for each picture.
        static WIC: std::cell::RefCell<Option<IWICImagingFactory>> = const { std::cell::RefCell::new(None) };
    }
    unsafe {
        let wic: IWICImagingFactory = WIC.with_borrow_mut(|kept| match kept {
            Some(wic) => Ok(wic.clone()),
            None => CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).inspect(|wic| *kept = Some(wic.clone())),
        })?;
        // 32bppBGR, not BGRA: the alpha byte of a capture is 0 in many places (GDI-drawn windows, the background), and
        // a scaler that honours alpha turned those parts black.
        let mut source: IWICBitmapSource = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGR, w * 4, buf)?.cast()?;
        let (ow, oh) = out;
        if (ow, oh) != (w, h) {
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, ow, oh, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let bgr = wic.CreateFormatConverter()?;
        bgr.Initialize(&source, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

        let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), 0x4000_0000 /* GENERIC_WRITE */)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut props) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut props)?;
        let (frame, props) = (frame.unwrap(), props.unwrap());
        let name = PROPBAG2 { pstrName: windows::core::PWSTR(w!("ImageQuality").as_ptr() as *mut _), ..Default::default() };
        let value = VARIANT::from(quality.clamp(1, 100) as f32 / 100.0);
        props.Write(1, &name, &value)?;
        frame.Initialize(&props)?;
        frame.SetSize(ow, oh)?;
        frame.WriteSource(&bgr, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        drop(stream);
        Ok(std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
    }
}

#[cfg(test)]
mod crop_tests {
    use super::{BLANK_FOR, Surface, copy_from, covered, forget_moved, hidden_behind, hides_some, not_pictured, still_blank};

    #[test]
    fn a_window_crop_starts_at_its_unclipped_corner() {
        let crop = |region| super::crop_rect(region, Some([-15, 8, 55, 60]), (100, 50));
        let part = crop(Some([10, 7, 70, 45])).unwrap().unwrap();
        assert_eq!(part.asked, Some([-5, 15, 70, 45]));
        assert_eq!(part.rect, [0, 15, 55, 35]);
        let whole = crop(None).unwrap().unwrap();
        assert_eq!((whole.rect, whole.asked), ([0, 8, 55, 42], None));
        assert_eq!(crop(Some([70, 0, 1, 1])).err().unwrap(),
            "nothing captured: the region 55,8,1,1 is wholly outside the window");
    }

    #[test]
    fn a_screen_crop_distinguishes_empty_outside_and_full_screen() {
        let crop = |region| super::crop_rect(region, None, (100, 50));
        assert!(crop(None).unwrap().is_none());
        let part = crop(Some([99, 49, 1, 1])).unwrap().unwrap();
        assert_eq!((part.rect, part.asked), ([99, 49, 1, 1], None));
        for (w, h) in [(0, 1), (1, 0), (-1, 1), (1, -1)] {
            assert!(crop(Some([0, 0, w, h])).err().unwrap().contains("positive width and height"));
        }
        assert!(crop(Some([0, 50, 1, 1])).err().unwrap().contains("wholly outside the screen"));
    }

    #[test]
    fn only_the_windows_own_picture_is_copied_from() {
        // Same DPI: the frame's place and size as they are.
        assert_eq!(copy_from((7, 0), (100, 80), 1.0, (114, 87)), Some([7, 0, 100, 80]));
        // A window of a lower DPI printed smaller: the part is smaller too, inside its picture.
        assert_eq!(copy_from((10, 0), (100, 80), 0.8, (120, 90)), Some([8, 0, 80, 64]));
        // Never from outside the picture, where the surface may still hold the window drawn before: a higher
        // DPI (the part would reach past the picture), a frame that starts before it.
        for (offset, size, k, pic) in [((0, 0), (4, 2), 1.5, (4, 2)), ((1, 0), (4, 2), 1.5, (4, 2)), ((-2, -1), (10, 10), 1.0, (6, 5)), ((0, 0), (9000, 9000), 3.0, (640, 480))] {
            let [x, y, w, h] = copy_from(offset, size, k, pic).unwrap();
            assert!(x >= 0 && y >= 0 && w > 0 && h > 0 && x + w <= pic.0 && y + h <= pic.1, "{offset:?} {size:?} {k} {pic:?}: {x},{y},{w},{h}");
        }
        assert_eq!(copy_from((0, 0), (4, 2), 1.5, (4, 2)), Some([0, 0, 4, 2]));
        // Nothing to copy: a frame one pixel wide at a third of the system's DPI is no pixel of the picture; a
        // frame wholly past the picture. Such a window is not drawn, and so hides nothing (`hides` in the loop).
        assert_eq!(copy_from((0, 0), (1, 1), 96.0 / 288.0, (1, 1)), None);
        assert_eq!(copy_from((0, 0), (1, 30), 96.0 / 288.0, (1, 30)), None);
        assert_eq!(copy_from((50, 0), (10, 10), 1.0, (40, 40)), None);
        assert_eq!(copy_from((2, 1), (4, 2), 1.5, (4, 2)), None, "the frame's place scales to past the picture");
    }

    #[test]
    fn a_black_window_that_moved_is_forgotten_at_once() {
        let t = std::time::Instant::now();
        let (a, b) = ([0, 0, 63, 63], [500, 0, 563, 63]);
        let mut blank = vec![(1, a, t), (2, a, t)];
        forget_moved(&mut blank, 1, a);
        assert_eq!(blank.len(), 2, "still there: kept");
        forget_moved(&mut blank, 1, b);
        assert_eq!(blank.iter().map(|x| x.0).collect::<Vec<_>>(), [2], "moved: forgotten, the other window is not");
        // Back at the old place within the second: nothing says it was black there.
        assert!(!still_blank(blank.iter().find(|x| x.0 == 1).map(|x| (x.1, Duration::ZERO)), a));
        forget_moved(&mut blank, 3, b);
        assert_eq!(blank.len(), 1);
    }

    #[test]
    fn a_surface_for_both_windows_is_tried_first_then_one_for_this_window() {
        assert_eq!(Surface::sizes(40, 30, None, false), [(40, 30)]);
        assert_eq!(Surface::sizes(50, 10, Some((40, 30)), false), [(50, 30), (50, 10)], "if the larger cannot be had, the smaller");
        assert_eq!(Surface::sizes(16_000, 128, Some((128, 16_000)), false), [(16_000, 16_000), (16_000, 128)]);
        assert_eq!(Surface::sizes(600, 20_000, Some((20_000, 600)), false), [(600, 20_000)], "both together are over the limit");
        assert_eq!(Surface::sizes(20, 20, Some((40, 30)), true), [(20, 20)]);
        assert_eq!(Surface::sizes(60, 40, Some((40, 30)), false), [(60, 40)]);
    }

    #[test]
    fn a_window_that_failed_matters_only_when_something_was_left_out_behind_it() {
        // Front to back: a window, one hidden behind it, one beside both, one wholly off the screen (hidden, empty).
        let frames = [[0, 0, 100, 100], [10, 10, 50, 50], [200, 0, 300, 100], [0, 0, 0, 0]];
        let behind = [false, true, false, true];
        assert!(hides_some(0, &frames, &behind));
        assert!(!hides_some(2, &frames, &behind), "nothing behind it was left out: no second composing for it");
        assert!(!hides_some(1, &frames, &behind) && !hides_some(3, &frames, &behind));
        // What is in front of a window does not count, only what is behind.
        assert!(!hides_some(1, &[[10, 10, 50, 50], [0, 0, 100, 100]], &[true, false]));
    }

    #[test]
    fn a_window_wholly_behind_solid_ones_is_not_drawn() {
        let big = [0, 0, 100, 100];
        assert!(covered([10, 10, 50, 50], &[big]) && covered(big, &[big]));
        assert!(!covered([10, 10, 101, 50], &[big]) && !covered([-1, 10, 50, 50], &[big]) && !covered([10, 10, 50, 50], &[]));
        // Two windows side by side cover one behind both; a gap of one pixel between them does not.
        assert!(covered([20, 20, 80, 80], &[[0, 0, 50, 100], [50, 0, 100, 100]]));
        assert!(!covered([20, 20, 80, 80], &[[0, 0, 50, 100], [51, 0, 100, 100]]));
        // Four tiles with a hole in the middle, then the hole plugged.
        let ring = [[0, 0, 100, 40], [0, 60, 100, 100], [0, 40, 40, 60], [60, 40, 100, 60]];
        assert!(!covered([10, 10, 90, 90], &ring));
        assert!(covered([10, 10, 90, 90], &[ring[0], ring[1], ring[2], ring[3], [40, 40, 60, 60]]));
        // Nothing of it on the screen: nothing to draw.
        assert!(covered([5, 5, 5, 90], &[]) && covered([9, 9, 3, 3], &[]));

        // Front to back. A solid window hides the one inside its frame, not the one that sticks out.
        assert_eq!(hidden_behind(&[(big, true), ([10, 10, 50, 50], true), ([50, 50, 150, 150], true)]), [false, true, false]);
        // A layered (maybe see-through) window in front hides nothing, and is itself hidden like any other.
        assert_eq!(hidden_behind(&[(big, false), ([10, 10, 50, 50], true)]), [false, false]);
        assert_eq!(hidden_behind(&[(big, true), ([10, 10, 50, 50], false), ([10, 10, 50, 50], true)]), [false, true, true]);
        // A hidden window covers nothing itself (it is not drawn), which changes nothing: what hides it hides more.
        assert_eq!(hidden_behind(&[(big, true), ([0, 0, 100, 100], true), ([0, 0, 100, 101], true)]), [false, true, false]);
        assert_eq!(hidden_behind(&[]), [false; 0]);
    }
    use std::time::Duration;

    /// The surface GDI draws on is read straight from memory: what is drawn is there, row by row from the top,
    /// and a larger surface is kept when a smaller one is asked for (one for every window).
    #[test]
    fn a_surface_is_read_where_gdi_drew() {
        use windows::Win32::Foundation::{COLORREF, RECT};
        use windows::Win32::Graphics::Gdi::{BLACKNESS, CreateSolidBrush, DeleteObject, FillRect, PatBlt};
        unsafe {
            let mut slot = None;
            let (dc, bits) = {
                let s = Surface::fit(&mut slot, 40, 30, false).unwrap();
                assert!((s.w, s.h) == (40, 30) && s.all_black(40, 30), "a new surface is black");
                let brush = CreateSolidBrush(COLORREF(0x0010_2030)); // blue 0x10, green 0x20, red 0x30
                FillRect(s.dc, &RECT { left: 5, top: 2, right: 7, bottom: 3 }, brush);
                let _ = DeleteObject(brush.into());
                let px = s.pixels();
                assert_eq!(px.len(), 40 * 30 * 4);
                assert_eq!(px[(2 * 40 + 5) * 4..][..3], [0x10, 0x20, 0x30], "row 2 from the top, column 5");
                assert_eq!(px[(2 * 40 + 4) * 4..][..3], [0, 0, 0]);
                assert!(!s.all_black(40, 30) && s.all_black(5, 30) && s.all_black(40, 2), "only the part asked about counts");
                (s.dc, s.bits)
            };
            // Smaller: the same surface. Wiped as the capture wipes it, it reads black again.
            let s = Surface::fit(&mut slot, 10, 10, false).unwrap();
            assert!(s.dc == dc && s.bits == bits && (s.w, s.h) == (40, 30));
            let _ = PatBlt(s.dc, 0, 0, 40, 30, BLACKNESS);
            assert!(s.all_black(40, 30));
            // Larger one way: a new one that holds both. Exact: just that size.
            assert_eq!(Surface::fit(&mut slot, 50, 10, false).map(|s| (s.w, s.h)), Some((50, 30)));
            assert_eq!(Surface::fit(&mut slot, 20, 20, true).map(|s| (s.w, s.h)), Some((20, 20)));
            // A very wide window, then a very tall one: each fits by itself, both together would be too large.
            assert_eq!(Surface::fit(&mut slot, 20_000, 600, false).map(|s| (s.w, s.h)), Some((20_000, 600)));
            assert_eq!(Surface::fit(&mut slot, 600, 20_000, false).map(|s| (s.w, s.h)), Some((600, 20_000)));
            assert_eq!(Surface::fit(&mut slot, 700, 100, false).map(|s| (s.w, s.h)), Some((700, 20_000)));
            // What is copied from a surface that was wiped as far as it is copied has nothing of the window before.
            let brush = CreateSolidBrush(COLORREF(0x0000_ff00));
            let s = Surface::fit(&mut slot, 8, 4, true).unwrap();
            FillRect(s.dc, &RECT { left: 0, top: 0, right: 8, bottom: 4 }, brush);
            let _ = DeleteObject(brush.into());
            assert!(!s.all_black(8, 4));
            let _ = PatBlt(s.dc, 0, 0, 6, 3, BLACKNESS); // a 4 x 2 window copied at 1.5: 6 x 3
            assert!(s.all_black(6, 3) && !s.all_black(7, 3) && !s.all_black(6, 4));
            assert!(Surface::fit(&mut slot, 0, 20, true).is_none() && Surface::fit(&mut slot, 100_000, 100_000, false).is_none());
        }
    }

    #[test]
    fn a_window_that_came_out_black_is_left_out_but_never_for_long() {
        let rect = [10, 10, 73, 73];
        assert!(still_blank(Some((rect, Duration::from_millis(999))), rect));
        assert!(!still_blank(None, rect), "never seen: drawn");
        assert!(!still_blank(Some((rect, BLANK_FOR)), rect), "looked at again after a second");
        assert!(!still_blank(Some((rect, Duration::ZERO)), [10, 10, 74, 73]), "resized: at once");
        assert!(!still_blank(Some((rect, Duration::ZERO)), [11, 11, 74, 74]), "moved: at once");
    }

    #[test]
    fn a_window_that_did_not_answer_is_asked_again_within_a_second() {
        assert!(!super::still_silent(None), "never asked: ask");
        assert!(super::still_silent(Some(Duration::from_millis(0))) && super::still_silent(Some(Duration::from_millis(999))));
        assert!(!super::still_silent(Some(Duration::from_millis(1000))));
    }

    #[test]
    fn only_the_input_indicator_is_kept_out_of_the_picture() {
        assert!(not_pictured("UAC Input Indicator") && not_pictured("UAC_InputIndicatorOverlayWnd"));
        // Windows of apps, their menus and bubbles, other system windows: all drawn.
        for class in ["Chrome_WidgetWin_1", "Chrome_WidgetWin_2", "#32768", "ConsoleWindowClass", "Shell_TrayWnd", "tooltips_class32", ""] {
            assert!(!not_pictured(class), "{class}");
        }
    }

    #[test]
    fn a_window_is_told_by_the_part_of_its_frame_on_the_screen() {
        use doppel_proto::{WinKind, WinRect};
        use windows::Win32::Foundation::{HWND, RECT};
        let hwnd = HWND(0x1234 as _);
        let frame = |l, t, r, b| RECT { left: l, top: t, right: r, bottom: b };
        let told = |f| super::told(hwnd, &f, WinKind::Menu, (1920, 1200));
        assert_eq!(told(frame(100, 50, 900, 650)), Some(WinRect { rect: [100, 50, 900, 650], id: 0x1234, kind: WinKind::Menu }));
        assert_eq!(told(frame(-8, -8, 1928, 1208)).map(|w| w.rect), Some([0, 0, 1920, 1200]), "a maximized window's frame is cut to the screen");
        assert_eq!(told(frame(1900, 1100, 2400, 1500)).map(|w| w.rect), Some([1900, 1100, 1920, 1200]));
        assert_eq!(told(frame(2000, 0, 2400, 500)), None, "wholly off the screen: not in the picture");
    }

    #[test]
    fn a_part_of_a_picture_is_its_own_rows() {
        // 4 x 3, each pixel numbered by its place.
        let px: Vec<u8> = (0..12u8).flat_map(|i| [i, i, i, 255]).collect();
        let part = super::cut(&px, 4, [1, 1, 2, 2]);
        assert_eq!(part.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<_>>(), [5, 6, 9, 10]);
        assert_eq!(super::cut(&px, 4, [0, 0, 4, 3]), px);
    }
}
