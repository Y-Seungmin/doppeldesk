//! `doppel watch`: a window that shows the agent desktop like a remote desktop: the picture in full colour (JPEG
//! frames, up to about 10 a second), a pointer that glides to where the agent acts with a ring on each click, and a
//! line at the bottom saying what it just did. It only watches; it finds sessions and beats in `view.json` the same
//! way `doppel view` does, asking for JPEG frames sized to the window.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use doppel_proto::{LIVE_JPEG_NAME, LastAction, Live, VIEW_NAME, View, encode_view};
use windows::Win32::Foundation::{COLORREF, GENERIC_READ, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen, CreateSolidBrush, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FF_DONTCARE,
    FW_NORMAL, FillRect, GetStockObject, HALFTONE, HDC, HGDIOBJ, InvalidateRect, NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PS_SOLID, Polygon, SRCCOPY, SelectObject, SetBkMode, SetStretchBltMode, SetTextColor, StretchDIBits, TRANSPARENT,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetMessageW,
    IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SW_SHOW, SetTimer, ShowWindow, TranslateMessage,
    WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, w};

use crate::mailbox::write_in_place;
use crate::view::{Source, read_live, refresh};

const BAR: i32 = 34; // status line height, in window pixels
const GLIDE: Duration = Duration::from_millis(280);
const RING: Duration = Duration::from_millis(500);
const BACKGROUND: COLORREF = COLORREF(0x0020_1a16); // BGR
const BAR_BG: COLORREF = COLORREF(0x0030_2a24);

struct Frame {
    w: i32,
    h: i32,
    bgra: Vec<u8>,
}

struct State {
    local: PathBuf,
    sources: Vec<Source>,
    beat: u64,
    last_beat: Instant,
    shown: Option<(String, PathBuf, Live)>,
    frame: Option<Frame>,
    action: Option<(LastAction, Instant)>,
    /// Pointer in agent desktop pixels: where it glides from and to.
    from: Option<(f64, f64)>,
    to: Option<(f64, f64)>,
    glide_start: Instant,
    ring: Option<((f64, f64), Instant)>,
    wic: IWICImagingFactory,
}

thread_local! {
    static STATE: std::cell::RefCell<Option<State>> = const { std::cell::RefCell::new(None) };
}

pub fn run() -> Result<(), String> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?).join("doppeldesk");
        let mut sources = Vec::new();
        refresh(&mut sources, &local);
        let now = Instant::now();
        STATE.with_borrow_mut(|s| {
            *s = Some(State {
                local,
                sources,
                beat: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs()),
                last_beat: now - Duration::from_secs(10),
                shown: None,
                frame: None,
                action: None,
                from: None,
                to: None,
                glide_start: now,
                ring: None,
                wic,
            })
        });

        let instance = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let class = w!("DoppeldeskWatch");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            &HSTRING::from("doppeldesk - 에이전트 화면"),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1300,
            860,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = ShowWindow(hwnd, SW_SHOW);
        SetTimer(Some(hwnd), 1, 33, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TIMER => {
                let changed = STATE.with_borrow_mut(|s| s.as_mut().map(|s| tick(s, hwnd)).unwrap_or(false));
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                LRESULT(0)
            }
            WM_SIZE => {
                STATE.with_borrow_mut(|s| {
                    if let Some(s) = s.as_mut() {
                        s.last_beat = Instant::now() - Duration::from_secs(10); // ask for frames of the new size now
                    }
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                STATE.with_borrow(|s| {
                    if let Some(s) = s.as_ref() {
                        paint(s, hwnd, hdc);
                    }
                });
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

fn client(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    r
}

/// Beat, pick up new frames and actions, advance the pointer. True when the window needs repainting.
fn tick(s: &mut State, hwnd: HWND) -> bool {
    let now = Instant::now();
    if now - s.last_beat >= Duration::from_secs(1) {
        s.last_beat = now;
        s.beat += 1;
        refresh(&mut s.sources, &s.local);
        let r = client(hwnd);
        let v = View { beat: s.beat, width: (r.right - r.left).max(64) as u32, height: (r.bottom - r.top - BAR).max(64) as u32, jpeg: true };
        for src in &s.sources {
            let _ = write_in_place(&src.dir.join(VIEW_NAME), &encode_view(&v));
        }
    }
    let mut changed = false;
    // Stay on the session shown while it is alive; otherwise take whichever has news.
    let current = s.shown.as_ref().map(|(_, d, _)| d.clone());
    let current_alive = s.sources.iter().any(|x| Some(&x.dir) == current.as_ref() && x.seen.is_some_and(|t| t.elapsed() < Duration::from_secs(5)));
    for i in 0..s.sources.len() {
        let (name, dir, seen_frame) = (s.sources[i].name.clone(), s.sources[i].dir.clone(), s.sources[i].frame);
        let Some(l) = read_live(&dir) else { continue };
        let old = s.shown.as_ref().filter(|(_, d, _)| *d == dir).map(|(_, _, l)| l.clone());
        if old.as_ref() == Some(&l) || (current_alive && Some(&dir) != current.as_ref()) {
            continue;
        }
        if l.frame == seen_frame && old.is_none() {
            continue; // a frame left behind by a stopped session
        }
        s.sources[i].seen = Some(now);
        if l.jpeg && old.as_ref().is_none_or(|o| o.frame != l.frame) {
            if let Some(f) = decode(&s.wic, &dir.join(LIVE_JPEG_NAME)) {
                s.frame = Some(f);
            }
            s.sources[i].frame = l.frame;
        }
        if let Some(a) = &l.action
            && old.as_ref().and_then(|o| o.action.as_ref()).is_none_or(|o| o.n != a.n)
        {
            if let (Some(x), Some(y)) = (a.x, a.y) {
                s.from = Some(pointer_now(s, now));
                s.to = Some((x as f64, y as f64));
                s.glide_start = now;
                if a.kind.contains("click") {
                    s.ring = Some(((x as f64, y as f64), now + GLIDE));
                }
            }
            s.action = Some((a.clone(), now));
        }
        s.shown = Some((name, dir, l));
        changed = true;
    }
    let gliding = now - s.glide_start < GLIDE + Duration::from_millis(40);
    let ringing = s.ring.is_some_and(|(_, t)| now < t + RING + Duration::from_millis(40));
    changed || gliding || ringing || s.action.as_ref().is_some_and(|(_, t)| t.elapsed().as_millis() % 1000 < 40)
}

fn pointer_now(s: &State, now: Instant) -> (f64, f64) {
    let Some(to) = s.to else { return s.from.unwrap_or((0.0, 0.0)) };
    let Some(from) = s.from else { return to };
    let t = ((now - s.glide_start).as_secs_f64() / GLIDE.as_secs_f64()).clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(3); // ease out
    (from.0 + (to.0 - from.0) * e, from.1 + (to.1 - from.1) * e)
}

fn decode(wic: &IWICImagingFactory, path: &std::path::Path) -> Option<Frame> {
    unsafe {
        let dec = wic.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).ok()?;
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        Some(Frame { w: w as i32, h: h as i32, bgra })
    }
}

/// The picture's place in the window: centred, aspect kept, above the status line.
fn picture_rect(area: RECT, f: &Frame) -> RECT {
    let (aw, ah) = ((area.right - area.left) as f64, (area.bottom - area.top - BAR) as f64);
    let k = (aw / f.w as f64).min(ah / f.h as f64);
    let (w, h) = ((f.w as f64 * k) as i32, (f.h as f64 * k) as i32);
    let (x, y) = (area.left + (aw as i32 - w) / 2, area.top + (ah as i32 - h) / 2);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

unsafe fn paint(s: &State, hwnd: HWND, target: HDC) {
    unsafe {
        let area = client(hwnd);
        let (cw, ch) = (area.right - area.left, area.bottom - area.top);
        let dc = CreateCompatibleDC(Some(target));
        let bmp = CreateCompatibleBitmap(target, cw, ch);
        let old = SelectObject(dc, bmp.into());
        let bg = CreateSolidBrush(BACKGROUND);
        FillRect(dc, &area, bg);
        let _ = DeleteObject(bg.into());

        let now = Instant::now();
        if let (Some(f), Some((_, _, live))) = (&s.frame, &s.shown) {
            let pr = picture_rect(area, f);
            SetStretchBltMode(dc, HALFTONE);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: f.w,
                    biHeight: -f.h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            StretchDIBits(dc, pr.left, pr.top, pr.right - pr.left, pr.bottom - pr.top, 0, 0, f.w, f.h, Some(f.bgra.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY);
            // Agent desktop pixels -> window pixels.
            let (sx, sy) = ((pr.right - pr.left) as f64 / live.screen_width.max(1) as f64, (pr.bottom - pr.top) as f64 / live.screen_height.max(1) as f64);
            let map = |p: (f64, f64)| (pr.left + (p.0 * sx) as i32, pr.top + (p.1 * sy) as i32);
            if let Some(((rx, ry), t)) = s.ring
                && now >= t
                && now < t + RING
            {
                let k = (now - t).as_secs_f64() / RING.as_secs_f64();
                let (cx, cy) = map((rx, ry));
                let r = (8.0 + 30.0 * k) as i32;
                let pen = CreatePen(PS_SOLID, ((1.0 - k) * 5.0).max(1.0) as i32, COLORREF(0x0000_a5ff)); // orange
                let op = SelectObject(dc, pen.into());
                let ob = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = Ellipse(dc, cx - r, cy - r, cx + r, cy + r);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                let _ = DeleteObject(pen.into());
            }
            if s.to.is_some() {
                let (px, py) = map(pointer_now(s, now));
                draw_pointer(dc, px, py);
            }
        } else {
            let mut r = area;
            r.bottom -= BAR;
            text(dc, &mut r, "에이전트 화면을 기다리는 중 (에이전트가 세션을 시작하면 여기에 나타남)", COLORREF(0x00b0_b0b0), true);
        }

        let mut bar = RECT { left: area.left, top: area.bottom - BAR, right: area.right, bottom: area.bottom };
        let bb = CreateSolidBrush(BAR_BG);
        FillRect(dc, &bar, bb);
        let _ = DeleteObject(bb.into());
        bar.left += 14;
        bar.right -= 14;
        let line = match (&s.shown, &s.action) {
            (None, _) => "연결된 에이전트 화면 없음".to_string(),
            (Some((name, ..)), None) => format!("{} · 아직 한 일 없음", place(name)),
            (Some((name, ..)), Some((a, t))) => format!("{} · {} · {}", place(name), describe(a), ago(t.elapsed())),
        };
        text(dc, &mut bar, &line, COLORREF(0x00f0_f0f0), false);

        let _ = BitBlt(target, 0, 0, cw, ch, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
    }
}

unsafe fn draw_pointer(dc: HDC, x: i32, y: i32) {
    // A classic arrow, 1.4 times the usual size so it reads on a scaled-down picture.
    const SHAPE: [(f64, f64); 7] = [(0.0, 0.0), (0.0, 17.0), (4.0, 13.0), (7.0, 20.0), (10.0, 19.0), (7.0, 12.0), (12.0, 12.0)];
    let pts: Vec<POINT> = SHAPE.iter().map(|&(dx, dy)| POINT { x: x + (dx * 1.4) as i32, y: y + (dy * 1.4) as i32 }).collect();
    unsafe {
        let pen = CreatePen(PS_SOLID, 2, COLORREF(0));
        let brush = CreateSolidBrush(COLORREF(0x00ff_ffff));
        let op = SelectObject(dc, pen.into());
        let ob = SelectObject(dc, HGDIOBJ(brush.0));
        let _ = Polygon(dc, &pts);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        let _ = DeleteObject(pen.into());
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn text(dc: HDC, r: &mut RECT, s: &str, color: COLORREF, center: bool) {
    unsafe {
        let font = CreateFontW(
            19, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, FF_DONTCARE.0 as u32, &HSTRING::from("Malgun Gothic"),
        );
        let of = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, color);
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        let fmt = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if center { windows::Win32::Graphics::Gdi::DT_CENTER } else { DT_LEFT };
        DrawTextW(dc, &mut wide, r, fmt);
        SelectObject(dc, of);
        let _ = DeleteObject(font.into());
    }
}

fn place(source: &str) -> String {
    if source == "sandbox" { "샌드박스".into() } else { "숨은 화면".into() }
}

fn ago(d: Duration) -> String {
    match d.as_secs() {
        0 => "방금".into(),
        s if s < 60 => format!("{s}초 전"),
        s => format!("{}분 전", s / 60),
    }
}

fn short(s: &str, n: usize) -> String {
    let one: String = s.replace(['\r'], "").replace('\n', " ⏎ ").replace('\t', " ⇥ ");
    let cut: String = one.chars().take(n).collect();
    if cut.chars().count() < one.chars().count() { format!("{cut}…") } else { cut }
}

/// The status line's words for an action, in Korean for the person watching.
pub fn describe(a: &LastAction) -> String {
    let (name, value) = match a.text.split_once('\u{1f}') {
        Some((n, v)) => (n, v),
        None => (a.text.as_str(), ""),
    };
    let target = if name.is_empty() {
        a.x.zip(a.y).map(|(x, y)| format!("({x}, {y})")).unwrap_or_default()
    } else {
        format!("\"{}\"", short(name, 30))
    };
    match a.kind.as_str() {
        "click" => format!("{target} 클릭"),
        "right_click" => format!("{target} 오른쪽 클릭"),
        "double_click" => format!("{target} 더블클릭"),
        "type" => format!("글자 입력: \"{}\"", short(&a.text, 40)),
        "key" => format!("키 누름: {}", a.text),
        "scroll" => format!("스크롤 {}", if a.text == "down" { "아래로" } else { "위로" }),
        "drag" => format!("{target}까지 끌기"),
        "launch" => format!("프로그램 실행: {}", a.text.rsplit(['\\', '/']).next().unwrap_or(&a.text)),
        "set_value" => format!("{target} 칸에 입력: \"{}\"", short(value, 40)),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(kind: &str, x: Option<i32>, text: &str) -> LastAction {
        LastAction { n: 1, kind: kind.into(), x, y: x, text: text.into() }
    }

    #[test]
    fn describes_actions_in_korean() {
        assert_eq!(describe(&act("click", Some(10), "")), "(10, 10) 클릭");
        assert_eq!(describe(&act("click", Some(10), "Save")), "\"Save\" 클릭");
        assert_eq!(describe(&act("type", None, "hi\nthere")), "글자 입력: \"hi ⏎ there\"");
        assert_eq!(describe(&act("key", None, "ctrl+s")), "키 누름: ctrl+s");
        assert_eq!(describe(&act("set_value", Some(1), "Field\u{1f}값")), "\"Field\" 칸에 입력: \"값\"");
        assert_eq!(describe(&act("launch", None, r"C:\Program Files\Edge\msedge.exe")), "프로그램 실행: msedge.exe");
        assert_eq!(describe(&act("type", None, &"가".repeat(50))), format!("글자 입력: \"{}…\"", "가".repeat(40)));
    }

    #[test]
    fn picture_keeps_aspect_and_leaves_room_for_the_bar() {
        let f = Frame { w: 1920, h: 1200, bgra: Vec::new() };
        let r = picture_rect(RECT { left: 0, top: 0, right: 1000, bottom: 700 }, &f);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1000, 625));
        assert!(r.bottom <= 700 - BAR);
    }
}
