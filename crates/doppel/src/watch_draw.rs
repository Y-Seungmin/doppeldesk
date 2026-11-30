//! What `doppel watch` draws with: Direct2D shapes and pictures, DirectWrite text, on the window's own render
//! target. Coordinates are window pixels (the target's DPI is set to 96, so one unit is one pixel); a font's size
//! is given as on a 96 DPI screen and drawn `Canvas::scale` times as big; colours are (r, g, b) with an opacity
//! from 0 to 1.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, E_FAIL, HWND, RECT};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_BRUSH_PROPERTIES, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_BRUSH_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, D2D1_LINE_JOIN_ROUND,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_DEFAULT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1DCRenderTarget, ID2D1Factory, ID2D1Geometry, ID2D1HwndRenderTarget, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1SolidColorBrush, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_RENDERING_MODE_GDI_CLASSIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapInterpolationModeFant};
use windows::core::{HSTRING, Interface};
use windows_numerics::{Matrix3x2, Vector2};

pub type Rgb = (u8, u8, u8);

/// Which of the window's typefaces: the one for text, the one for headings, the one whose glyphs are icons, the
/// one for what a person types into an app (`FAMILIES`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Face {
    Text,
    Display,
    Icons,
    Typed,
}

/// A font: its face, its size (the em, in pixels of a 96 DPI screen) and weight (400 normal, 600 semibold).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Font {
    pub face: Face,
    pub size: f32,
    pub weight: i32,
}

impl Font {
    pub const fn text(size: f32, weight: i32) -> Font {
        Font { face: Face::Text, size, weight }
    }

    pub const fn icon(size: f32) -> Font {
        Font { face: Face::Icons, size, weight: 400 }
    }

    pub const fn typed(size: f32) -> Font {
        Font { face: Face::Typed, size, weight: 400 }
    }
}

/// The families asked for, per face, first the one of Windows 11 and then the one every Windows 10 has. What a
/// person types (an IME's composition) is in Malgun Gothic, Hangul too: Windows' own Korean font, the one an app's
/// box shows typed Korean in unless it chose another, so it keeps its shape when it is committed into it.
const FAMILIES: [[&str; 2]; 4] = [
    ["Segoe UI Variable Text", "Segoe UI"],
    ["Segoe UI Variable Display", "Segoe UI"],
    ["Segoe Fluent Icons", "Segoe MDL2 Assets"],
    ["Malgun Gothic", "Malgun Gothic"],
];
/// Whether what a person types, drawn as an app of the agent desktop draws it (`Canvas::text_as_pictured`), takes
/// GDI's shapes (stems on whole pixels, as a box of Windows' own draws its text) rather than DirectWrite's own.
const GDI_SHAPES: bool = true;

/// Hangul is in none of them: it is set in the Korean font a browser takes for it on this PC, the one that came
/// with Windows 11 24H2 where it is there, else the one every Windows has.
const HANGUL: [&str; 2] = ["Noto Sans KR", "Malgun Gothic"];

/// What `filter: grayscale(.7) brightness(.5)` makes of a colour: the picture of a session that is not heard
/// from any more, and what is drawn on it.
pub fn dimmed((r, g, b): Rgb) -> Rgb {
    let (r, g, b) = (r as f32, g as f32, b as f32);
    let keep = 0.3; // how much of the colour is left
    let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let of = |v: f32| ((grey + (v - grey) * keep) * 0.5).round().clamp(0.0, 255.0) as u8;
    (of(r), of(g), of(b))
}

/// A picture to draw: `bgra` is `w` x `h` pixels, top-down. `n` names the picture (another picture, another
/// number).
pub struct Pixels<'a> {
    pub n: u64,
    pub w: i32,
    pub h: i32,
    pub bgra: &'a [u8],
}

/// Text as one line whatever is in it: DirectWrite begins a new line at a line break also when it does not
/// wrap (a client's name, a window's title or what was typed may have one). Every character that ends a line or
/// is a control character is a space, one for one.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c }).collect()
}

/// By how much a picture `w` x `h` is made smaller to be a bitmap of a target that takes at most `max` pixels
/// a side (`shrunk`); 1: as it is.
fn shrink_by(w: i32, h: i32, max: u32) -> usize {
    (w.max(h).max(1) as usize).div_ceil(max.max(1) as usize)
}

/// Every `by`-th pixel of every `by`-th row of a picture `w` x `h`, and how wide and high that is.
fn shrunk(bgra: &[u8], w: usize, h: usize, by: usize) -> (Vec<u8>, usize, usize) {
    let (sw, sh) = (w.div_ceil(by), h.div_ceil(by));
    let mut out = Vec::with_capacity(sw * sh * 4);
    for y in (0..h).step_by(by) {
        for x in (0..w).step_by(by) {
            out.extend_from_slice(&bgra[(y * w + x) * 4..][..4]);
        }
    }
    (out, sw, sh)
}

/// The runs of Hangul in UTF-16 text: where each begins and how long it is.
fn hangul_runs(wide: &[u16]) -> Vec<(u32, u32)> {
    let hangul = |u: &u16| matches!(*u, 0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF);
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (i, _) in wide.iter().enumerate().filter(|(_, u)| hangul(u)) {
        match runs.last_mut() {
            Some((start, length)) if *start + *length == i as u32 => *length += 1,
            _ => runs.push((i as u32, 1)),
        }
    }
    runs
}

pub struct Canvas {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    /// The window's render target (`begin`), or in tests a picture's (`begin_picture`).
    target: Option<ID2D1RenderTarget>,
    /// The pictures last shown, as bitmaps of the target, and which one each is (`Pixels::n`); and the same
    /// pictures dimmed, when they were shown so. One of each for every place a picture is kept for (`SLOTS`).
    picture: [Option<(u64, ID2D1Bitmap)>; SLOTS],
    dim: [Option<(u64, ID2D1Bitmap)>; SLOTS],
    /// The family of each face that this PC has (`FAMILIES`), and the one for Hangul (`HANGUL`).
    families: [HSTRING; 4],
    hangul: HSTRING,
    /// Lines that are joined and ended round.
    round: Option<ID2D1StrokeStyle>,
    /// Pixels to one pixel of a 96 DPI screen (the window's DPI / 96): text is drawn that much bigger.
    pub scale: f32,
    /// How what is drawn is moved, per `group` that is open: its size and its shift (`placed`), those of the
    /// groups it is in included.
    moves: std::cell::RefCell<Vec<(f32, (f32, f32))>>,
}

/// A point as a group draws it: `size` times as far from the origin, then shifted. One group in another:
/// the inner's move first, then the outer's.
fn placed(outer: (f32, (f32, f32)), inner: (f32, (f32, f32))) -> (f32, (f32, f32)) {
    (inner.0 * outer.0, (inner.1.0 * outer.0 + outer.1.0, inner.1.1 * outer.0 + outer.1.1))
}

/// The move that makes what is drawn `size` times as large about the point `about`, and then shifts it.
fn about(size: f32, about: (f32, f32), shift: (f32, f32)) -> (f32, (f32, f32)) {
    (size, (about.0 * (1.0 - size) + shift.0, about.1 * (1.0 - size) + shift.1))
}

fn matrix((size, (x, y)): (f32, (f32, f32))) -> Matrix3x2 {
    Matrix3x2 { M11: size, M12: 0.0, M21: 0.0, M22: size, M31: x, M32: y }
}

/// How many pictures the canvas keeps a bitmap of at a time: each is drawn into a place of its own
/// (`Canvas::picture`'s `slot`), and stays until another picture is drawn there.
pub const SLOTS: usize = 15;

fn rect(r: RECT) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }
}

/// The rectangle a line of `width` is drawn along so that it covers the outermost `width` pixels inside `r`
/// (Direct2D centres a stroke on its path).
fn inner(r: RECT, width: f32) -> D2D_RECT_F {
    let h = width / 2.0;
    D2D_RECT_F { left: r.left as f32 + h, top: r.top as f32 + h, right: r.right as f32 - h, bottom: r.bottom as f32 - h }
}

/// How many boxes a shadow `spread` pixels wide is made of: one for every pixel and a half, some at least,
/// and not more than is worth drawing.
fn shadow_steps(spread: f32) -> i32 {
    if spread.is_finite() { (spread / 1.5).ceil().clamp(6.0, 40.0) as i32 } else { 6 }
}

fn colour(c: Rgb, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: a.clamp(0.0, 1.0) }
}

impl Canvas {
    pub fn new() -> windows::core::Result<Canvas> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            let _ = dw.GetSystemFontCollection(&mut fonts, false);
            let has = |name: &str| {
                let (mut at, mut there) = (0u32, windows::core::BOOL::from(false));
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(&HSTRING::from(name), &mut at, &mut there).is_ok() && there.as_bool())
            };
            let families = FAMILIES.map(|[first, second]| HSTRING::from(if has(first) { first } else { second }));
            let hangul = HSTRING::from(if has(HANGUL[0]) { HANGUL[0] } else { HANGUL[1] });
            let joins = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
            let round = d2d.CreateStrokeStyle(&joins, None).ok();
            Ok(Canvas { d2d, dw, target: None, picture: Default::default(), dim: Default::default(), families, hangul, round, scale: 1.0, moves: Default::default() })
        }
    }

    /// Start a paint of the window's `w` x `h` client area, on a screen of `scale` pixels to one of a 96 DPI
    /// screen. False when there is nothing to draw on; then nothing else may be called until the next `begin`.
    pub fn begin(&mut self, hwnd: HWND, w: i32, h: i32, scale: f32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        self.scale = scale;
        let size = D2D_SIZE_U { width: w as u32, height: h as u32 };
        unsafe {
            // A target that could not be made the window's size is made anew in this same paint: nothing asks
            // for another one while the window stays as it is.
            if let Some(t) = &self.target {
                let now = t.GetPixelSize();
                match t.cast::<ID2D1HwndRenderTarget>() {
                    Ok(h) if (now.width, now.height) == (size.width, size.height) || h.Resize(&size).is_ok() => {}
                    _ => self.target = None, // not the window's (a menu item's), or it could not be resized
                }
            }
            if self.target.is_none() {
                // 96 DPI: this window lays itself out in pixels.
                let props = D2D1_RENDER_TARGET_PROPERTIES { dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                let of = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: size, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
                self.target = self.d2d.CreateHwndRenderTarget(&props, &of).ok().and_then(|t| t.cast().ok());
                (self.picture, self.dim) = Default::default(); // a bitmap belongs to the target it was made for
            }
            let Some(t) = &self.target else { return false };
            t.BeginDraw();
            // No group is open: a paint that ended in the middle of one left nothing behind.
            self.moves.borrow_mut().clear();
            t.SetTransform(&Matrix3x2::identity());
        }
        true
    }

    /// Start drawing into the part `at` of a device context someone else paints (an owner-drawn menu item's, in
    /// WM_DRAWITEM), at `scale`; coordinates are then that part's, from its top-left corner. False when it cannot.
    pub fn begin_dc(&mut self, hdc: HDC, at: RECT, scale: f32) -> bool {
        unsafe {
            let dc = match self.target.as_ref().and_then(|t| t.cast::<ID2D1DCRenderTarget>().ok()) {
                Some(dc) => dc,
                None => {
                    let props = D2D1_RENDER_TARGET_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        ..Default::default()
                    };
                    let Ok(dc) = self.d2d.CreateDCRenderTarget(&props) else { return false };
                    (self.picture, self.dim) = Default::default();
                    dc
                }
            };
            if dc.BindDC(hdc, &at).is_err() {
                return false;
            }
            let Ok(t) = dc.cast::<ID2D1RenderTarget>() else { return false };
            self.scale = scale;
            t.BeginDraw();
            self.moves.borrow_mut().clear();
            t.SetTransform(&Matrix3x2::identity());
            self.target = Some(t);
        }
        true
    }

    /// Start drawing into a picture `w` x `h` instead of a window, at `scale` (a picture of what a window draws,
    /// taken without a screen; `picture_end` gives its pixels).
    #[cfg(test)]
    pub fn begin_picture(&mut self, w: u32, h: u32, scale: f32) -> Option<windows::Win32::Graphics::Imaging::IWICBitmap> {
        use windows::Win32::Graphics::Direct2D::Common::D2D1_ALPHA_MODE_PREMULTIPLIED;
        use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapCacheOnLoad};
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let bitmap = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            self.target = Some(self.d2d.CreateWicBitmapRenderTarget(&bitmap, &props).ok()?);
            (self.picture, self.dim) = Default::default();
            self.scale = scale;
            let t = self.target.as_ref()?;
            t.BeginDraw();
            self.moves.borrow_mut().clear();
            t.SetTransform(&Matrix3x2::identity());
            Some(bitmap)
        }
    }

    /// End drawing into the picture of `begin_picture`: its pixels, BGRA rows top first.
    #[cfg(test)]
    pub fn picture_end(&mut self, bitmap: &windows::Win32::Graphics::Imaging::IWICBitmap) -> Option<(u32, u32, Vec<u8>)> {
        self.end().ok()?;
        self.target = None;
        let (mut w, mut h) = (0, 0);
        unsafe {
            bitmap.GetSize(&mut w, &mut h).ok()?;
            let mut px = vec![0u8; (w * h * 4) as usize];
            bitmap.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
            Some((w, h, px))
        }
    }

    /// End the paint: Ok when it is on the window. A target the system took back (the display driver was
    /// restarted, the session changed) is made anew at the next `begin`: Err(true) then, so the caller asks for
    /// another paint; Err(false) for any other failure.
    pub fn end(&mut self) -> Result<(), bool> {
        let Some(t) = &self.target else { return Err(false) };
        unsafe { t.EndDraw(None, None) }.map_err(|e| {
            self.target = None;
            (self.picture, self.dim) = Default::default();
            e.code() == D2DERR_RECREATE_TARGET
        })
    }

    fn brush(&self, c: Rgb, a: f32) -> Option<(&ID2D1RenderTarget, ID2D1SolidColorBrush)> {
        let t = self.target.as_ref()?;
        Some((t, unsafe { t.CreateSolidColorBrush(&colour(c, a), None) }.ok()?))
    }

    pub fn clear(&self, c: Rgb) {
        if let Some(t) = &self.target {
            unsafe { t.Clear(Some(&colour(c, 1.0))) };
        }
    }

    pub fn fill(&self, r: RECT, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            unsafe { t.FillRectangle(&rect(r), &b) };
        }
    }

    pub fn fill_round(&self, r: RECT, radius: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            unsafe { t.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(r), radiusX: radius, radiusY: radius }, &b) };
        }
    }

    /// A line `width` wide along the inside of `r`'s edges.
    pub fn frame(&self, r: RECT, width: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            unsafe { t.DrawRectangle(&inner(r, width), &b, width, None) };
        }
    }

    /// A line `width` wide along the inside of the edges of `r` with its corners rounded by `radius`.
    pub fn frame_round(&self, r: RECT, radius: f32, width: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            let along = (radius - width / 2.0).max(0.0);
            unsafe { t.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: inner(r, width), radiusX: along, radiusY: along }, &b, width, None) };
        }
    }

    /// A soft shadow under the box `r` (corners `radius`), `spread` pixels wide and `down` pixels lower, at
    /// most `a` dark: boxes one over the other, each a little bigger and fainter, a pixel or two apart so that
    /// no step shows.
    pub fn shadow(&self, r: RECT, radius: f32, spread: f32, down: i32, a: f32) {
        self.soft(r, radius, spread, down, (0, 0, 0), a);
    }

    /// Light of the colour `c` round the box `r`, `spread` pixels wide, at most `a` strong: drawn before
    /// what the box holds, it shows round it only.
    pub fn glow(&self, r: RECT, radius: f32, spread: f32, c: Rgb, a: f32) {
        self.soft(r, radius, spread, 0, c, a);
    }

    fn soft(&self, r: RECT, radius: f32, spread: f32, down: i32, c: Rgb, a: f32) {
        let Some(t) = &self.target else { return };
        if !(spread > 0.0 && a > 0.0) {
            return;
        }
        let steps = shadow_steps(spread);
        for i in 1..=steps {
            let grow = spread * i as f32 / steps as f32;
            let box_ = D2D_RECT_F { left: r.left as f32 - grow, top: r.top as f32 - grow + down as f32, right: r.right as f32 + grow, bottom: r.bottom as f32 + grow + down as f32 };
            // Fainter the farther out: it ends without an edge.
            let part = 2.0 * (1.0 - (i as f32 - 0.5) / steps as f32) / steps as f32;
            if let Ok(b) = unsafe { t.CreateSolidColorBrush(&colour(c, a * part), None) } {
                unsafe { t.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: box_, radiusX: radius + grow, radiusY: radius + grow }, &b) };
            }
        }
    }

    pub fn ring(&self, centre: (i32, i32), radius: f32, width: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            let e = D2D1_ELLIPSE { point: Vector2 { X: centre.0 as f32, Y: centre.1 as f32 }, radiusX: radius, radiusY: radius };
            unsafe { t.DrawEllipse(&e, &b, width, None) };
        }
    }

    /// A filled circle.
    pub fn disc(&self, centre: (f32, f32), radius: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            unsafe { t.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: centre.0, Y: centre.1 }, radiusX: radius, radiusY: radius }, &b) };
        }
    }

    /// A quarter of a circle's line, beginning `turn` of a whole turn (0 to 1) clockwise from its top.
    pub fn quarter(&self, centre: (f32, f32), radius: f32, turn: f32, width: f32, c: Rgb, a: f32) {
        let at = |turn: f32| {
            let angle = turn * std::f32::consts::TAU;
            Vector2 { X: centre.0 + radius * angle.sin(), Y: centre.1 - radius * angle.cos() }
        };
        let Some((t, b)) = self.brush(c, a) else { return };
        unsafe {
            let Ok(shape) = self.d2d.CreatePathGeometry() else { return };
            let Ok(sink) = shape.Open() else { return };
            sink.BeginFigure(at(turn), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(turn + 0.25),
                size: D2D_SIZE_F { width: radius, height: radius },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_ok() {
                t.DrawGeometry(&shape, &b, width, self.round.as_ref());
            }
        }
    }

    /// The path through `points`, closed or left open.
    fn path(&self, points: &[(f32, f32)], closed: bool) -> Option<ID2D1PathGeometry> {
        let [first, rest @ ..] = points else { return None };
        unsafe {
            let shape = self.d2d.CreatePathGeometry().ok()?;
            let sink = shape.Open().ok()?;
            sink.BeginFigure(Vector2 { X: first.0, Y: first.1 }, if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
            sink.AddLines(&rest.iter().map(|p| Vector2 { X: p.0, Y: p.1 }).collect::<Vec<_>>());
            sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close().ok()?;
            Some(shape)
        }
    }

    /// One line from point to point (one stroke: where it turns, a see-through line is not drawn twice).
    pub fn lines(&self, points: &[(f32, f32)], width: f32, c: Rgb, a: f32) {
        if let (Some((t, b)), Some(shape)) = (self.brush(c, a), self.path(points, false)) {
            unsafe { t.DrawGeometry(&shape, &b, width, None) };
        }
    }

    /// A closed shape, filled, with an outline `width` wide whose corners are round.
    pub fn polygon(&self, points: &[(f32, f32)], fill: Rgb, outline: Rgb, width: f32, a: f32) {
        if let (Some((t, inside)), Some((_, edge)), Some(shape)) = (self.brush(fill, a), self.brush(outline, a), self.path(points, true)) {
            unsafe {
                t.FillGeometry(&shape, &inside, None);
                t.DrawGeometry(&shape, &edge, width, self.round.as_ref());
            }
        }
    }

    /// Draw only inside `r` until `unclip`.
    pub fn clip(&self, r: RECT) {
        if let Some(t) = &self.target {
            unsafe { t.PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED) };
        }
    }

    pub fn unclip(&self) {
        if let Some(t) = &self.target {
            unsafe { t.PopAxisAlignedClip() };
        }
    }

    /// Draw only inside `r` with its corners rounded by `radius`, until `unround`.
    pub fn round(&self, r: RECT, radius: f32) {
        let Some(t) = &self.target else { return };
        unsafe {
            let shape: Option<ID2D1Geometry> =
                self.d2d.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rect(r), radiusX: radius, radiusY: radius }).ok().and_then(|g| g.cast().ok());
            let mut how = D2D1_LAYER_PARAMETERS {
                contentBounds: rect(r),
                geometricMask: std::mem::ManuallyDrop::new(shape),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            t.PushLayer(&how, None);
            std::mem::ManuallyDrop::drop(&mut how.geometricMask);
        }
    }

    pub fn unround(&self) {
        if let Some(t) = &self.target {
            unsafe { t.PopLayer() };
        }
    }

    /// What is drawn until `ungroup` is one thing: `opacity` of it shows (0 to 1), `size` times as large
    /// about the point `at`, shifted by `shift`. `bounds`: where it is drawn at most, before it is moved.
    /// A group may be opened in another.
    pub fn group(&self, bounds: RECT, opacity: f32, size: f32, at: (f32, f32), shift: (f32, f32)) {
        let Some(t) = &self.target else { return };
        let mut moves = self.moves.borrow_mut();
        let now = placed(moves.last().copied().unwrap_or((1.0, (0.0, 0.0))), about(if size.is_finite() && size > 0.0 { size } else { 1.0 }, at, shift));
        moves.push(now);
        unsafe {
            t.SetTransform(&matrix(now));
            let how = D2D1_LAYER_PARAMETERS {
                contentBounds: rect(bounds),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: if opacity.is_finite() { opacity.clamp(0.0, 1.0) } else { 1.0 },
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            t.PushLayer(&how, None);
        }
    }

    pub fn ungroup(&self) {
        let Some(t) = &self.target else { return };
        let mut moves = self.moves.borrow_mut();
        if moves.pop().is_some() {
            unsafe {
                t.PopLayer();
                t.SetTransform(&matrix(moves.last().copied().unwrap_or((1.0, (0.0, 0.0)))));
            }
        }
    }

    /// One line of text laid out in a box `w` x `h`: cut with an ellipsis when it is longer, centred up and
    /// down, and across too when `centre`.
    fn layout(&self, s: &str, font: Font, w: f32, h: f32, centre: bool) -> Option<IDWriteTextLayout> {
        unsafe {
            let family = &self.families[font.face as usize];
            let format = self
                .dw
                .CreateTextFormat(family, None, DWRITE_FONT_WEIGHT(font.weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font.size * self.scale, &HSTRING::from("ko-kr"))
                .ok()?;
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if centre {
                let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            let dots = self.dw.CreateEllipsisTrimmingSign(&format).ok();
            let _ = format.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, dots.as_ref());
            let wide: Vec<u16> = one_line(s).encode_utf16().collect();
            // What a person types is measured as it is drawn (`GDI_SHAPES`): as wide as GDI sets it in an app.
            let layout = if font.face == Face::Typed && GDI_SHAPES {
                self.dw.CreateGdiCompatibleTextLayout(&wide, &format, w.max(0.0), h.max(0.0), 1.0, None, false).ok()?
            } else {
                self.dw.CreateTextLayout(&wide, &format, w.max(0.0), h.max(0.0)).ok()?
            };
            for (start, length) in hangul_runs(&wide).into_iter().filter(|_| font.face != Face::Typed) {
                let _ = layout.SetFontFamilyName(&self.hangul, DWRITE_TEXT_RANGE { startPosition: start, length });
            }
            Some(layout)
        }
    }

    /// One line of text in `r` (see `layout`).
    pub fn text(&self, r: RECT, s: &str, font: Font, c: Rgb, centre: bool) {
        let Some((t, b)) = self.brush(c, 1.0) else { return };
        let Some(layout) = self.layout(s, font, (r.right - r.left) as f32, (r.bottom - r.top) as f32, centre) else { return };
        unsafe { t.DrawTextLayout(Vector2 { X: r.left as f32, Y: r.top as f32 }, &layout, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP) };
    }

    /// `text` with grey edges, not ClearType's coloured ones: for letters drawn on the picture of a desktop.
    pub fn text_grey(&self, r: RECT, s: &str, font: Font, c: Rgb) {
        let Some(t) = &self.target else { return };
        unsafe { t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        self.text(r, s, font, c, false);
        unsafe { t.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_DEFAULT) };
    }

    /// How wide `s` is in `font`, in whole pixels (rounded up).
    pub fn width(&self, s: &str, font: Font) -> i32 {
        let Some(layout) = self.layout(s, font, 100_000.0, 100.0, false) else { return 0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if unsafe { layout.GetMetrics(&mut m) }.is_err() {
            return 0;
        }
        m.widthIncludingTrailingWhitespace.ceil() as i32
    }

    /// How wide `s` is in `font`, its size in pixels of the agent desktop, in whole pixels of it (rounded up).
    pub fn width_on_desktop(&self, s: &str, font: Font) -> u32 {
        self.width(s, Font { size: font.size / self.scale, ..font }).max(0) as u32
    }

    /// `s` in `font` (its size in pixels of the agent desktop), ink `c` on `back`, as the picture of the agent
    /// desktop would show it there in an app that sets it so: drawn `at` (across, down) on `w` x `h` pixels of the
    /// agent desktop, made as small as the guest makes its picture (`by`, across and down: WIC's Fant where that is
    /// smaller, as capture.rs does), then stretched onto `over` (left, top, right, bottom: window pixels) as the
    /// picture is (`picture`). Its letters come out as large, as dark and as soft as the app's own beside them, at
    /// any size the picture is shown in (the more so where the `w` x `h` begin on one of the picture's pixels).
    /// False when it could not be drawn.
    pub fn text_as_pictured(&self, wic: &IWICImagingFactory, over: [f32; 4], ((w, h), at): ((u32, u32), (f32, f32)), by: (f64, f64), (s, font): (&str, Font), (c, back): (Rgb, Rgb)) -> bool {
        let Some(t) = &self.target else { return false };
        // (A line of an app is never as large as this, with what lies before it to a pixel of the picture: nothing
        // larger is made.)
        if !(1..=4096).contains(&w) || !(1..=1024).contains(&h) || !over.iter().chain([&(by.0 as f32), &(by.1 as f32)]).all(|v| v.is_finite()) {
            return false;
        }
        let Ok((pixels, sw, sh)) = self.pictured(wic, ((w, h), at), by, (s, font), (c, back)) else { return false };
        // Opaque where it was drawn on the ground, see-through before it.
        let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        let Ok(bitmap) = (unsafe { t.CreateBitmap(D2D_SIZE_U { width: sw, height: sh }, Some(pixels.as_ptr().cast()), sw * 4, &props) }) else { return false };
        unsafe { t.DrawBitmap(&bitmap, Some(&D2D_RECT_F { left: over[0], top: over[1], right: over[2], bottom: over[3] }), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
        true
    }

    /// The pixels of `text_as_pictured` (BGRA, top-down) as the picture has them, and how wide and high that is.
    fn pictured(&self, wic: &IWICImagingFactory, ((w, h), at): ((u32, u32), (f32, f32)), by: (f64, f64), (s, font): (&str, Font), (c, back): (Rgb, Rgb)) -> windows::core::Result<(Vec<u8>, u32, u32)> {
        unsafe {
            let bitmap = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            };
            let app = self.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
            app.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            if GDI_SHAPES {
                let d = self.dw.CreateRenderingParams()?;
                app.SetTextRenderingParams(&self.dw.CreateCustomRenderingParams(d.GetGamma(), d.GetEnhancedContrast(), d.GetClearTypeLevel(), d.GetPixelGeometry(), DWRITE_RENDERING_MODE_GDI_CLASSIC)?);
            }
            let layout = self.layout(s, Font { size: font.size / self.scale, ..font }, w as f32 - at.0, h as f32 - at.1, false).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let ink = app.CreateSolidColorBrush(&colour(c, 1.0), None)?;
            let ground = app.CreateSolidColorBrush(&colour(back, 1.0), None)?;
            app.BeginDraw();
            // On the ground from `at` on; before it (left of the caret, above its line) nothing: what the picture has
            // there (the end of the letter before, the line above) shows through.
            app.Clear(Some(&colour(back, 0.0)));
            app.FillRectangle(&D2D_RECT_F { left: at.0, top: at.1, right: w as f32, bottom: h as f32 }, &ground);
            app.DrawTextLayout(Vector2 { X: at.0, Y: at.1 }, &layout, &ink, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            app.EndDraw(None, None)?;
            let (sw, sh) = (((w as f64 * by.0).round() as u32).clamp(1, w), ((h as f64 * by.1).round() as u32).clamp(1, h));
            let source: IWICBitmapSource = if (sw, sh) == (w, h) {
                bitmap.cast()?
            } else {
                let scaler = wic.CreateBitmapScaler()?;
                scaler.Initialize(&bitmap, sw, sh, WICBitmapInterpolationModeFant)?;
                scaler.cast()?
            };
            let mut pixels = vec![0u8; sw as usize * sh as usize * 4];
            source.CopyPixels(std::ptr::null(), sw * 4, &mut pixels)?;
            Ok((pixels, sw, sh))
        }
    }

    /// The picture `of` in `at`, its corners rounded by `radius`: all of the picture lies on `over` (left, top,
    /// right, bottom; it may be larger than `at`, or cover only a part of it, and only that part is drawn).
    /// `dim`: as a session that is not heard from shows (`dimmed`). Its bitmap is made once and kept until
    /// another picture is drawn into the same `slot` (one of `SLOTS`). False when it could not be drawn.
    pub fn picture(&mut self, slot: usize, of: Pixels, at: RECT, over: [f32; 4], radius: f32, dim: bool) -> bool {
        let Pixels { n, w, h, bgra } = of;
        let Some(t) = &self.target else { return false };
        let sized = over.iter().all(|v| v.is_finite()) && over[2] > over[0] && over[3] > over[1];
        if w <= 0 || h <= 0 || bgra.len() < w as usize * h as usize * 4 || at.right <= at.left || at.bottom <= at.top || !sized {
            return false;
        }
        // A target takes bitmaps up to a size of its own (8192 or 16384 pixels a side, by the graphics card): a
        // picture larger than that (big screens side by side) is kept at a whole part of its size, and
        // stretched that much more.
        let by = shrink_by(w, h, unsafe { t.GetMaximumBitmapSize() });
        let Some(kept) = (if dim { &mut self.dim } else { &mut self.picture }).get_mut(slot) else { return false };
        if kept.as_ref().is_none_or(|(of, _)| *of != n) {
            let props = D2D1_BITMAP_PROPERTIES {
                // The alpha byte of a decoded JPEG says nothing: the picture is opaque.
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let small: Vec<u8>;
            let (bgra, bw, bh) = if by > 1 {
                let (less, bw, bh) = shrunk(bgra, w as usize, h as usize, by);
                small = less;
                (&small[..], bw, bh)
            } else {
                (bgra, w as usize, h as usize)
            };
            let size = D2D_SIZE_U { width: bw as u32, height: bh as u32 };
            let grey: Vec<u8>;
            let pixels = if dim {
                grey = bgra[..bw * bh * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|p| {
                        let (r, g, b) = dimmed((p[2], p[1], p[0]));
                        [b, g, r, 0xff]
                    })
                    .collect();
                &grey[..]
            } else {
                bgra
            };
            *kept = unsafe { t.CreateBitmap(size, Some(pixels.as_ptr().cast()), bw as u32 * 4, &props) }.ok().map(|b| (n, b));
        }
        let Some((_, bitmap)) = kept.as_ref() else { return false };
        // Painted with the picture as the paint, so that its corners can be round: stretched from its own size
        // to the place it has.
        let (sx, sy) = ((over[2] - over[0]) / w as f32 * by as f32, (over[3] - over[1]) / h as f32 * by as f32);
        let stretch = Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: over[0], M32: over[1] };
        let how = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
        let Ok(paint) = (unsafe { t.CreateBitmapBrush(bitmap, Some(&how), Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: stretch })) }) else { return false };
        unsafe {
            // Beside the picture its edge would be drawn on and on: nothing is drawn there.
            t.PushAxisAlignedClip(&D2D_RECT_F { left: over[0], top: over[1], right: over[2], bottom: over[3] }, D2D1_ANTIALIAS_MODE_ALIASED);
            t.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(at), radiusX: radius, radiusY: radius }, &paint);
            t.PopAxisAlignedClip();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_one_line_whatever_is_in_it() {
        assert_eq!(one_line("Demo\nAgent"), "Demo Agent");
        assert_eq!(one_line("a\r\nb\tc\u{2028}d\u{2029}e\u{85}f\u{1b}g"), "a  b c d e f g");
        assert_eq!(one_line("한글 abc · 방금"), "한글 abc · 방금");
    }

    #[test]
    fn typed_text_is_drawn_as_the_picture_of_the_agent_desktop_has_an_app_s() {
        use windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory;
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
        let wic: IWICImagingFactory = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        let canvas = Canvas::new().unwrap();
        // A line of Malgun Gothic 16 pt (21.3 pixels a em), black on white, as wide as its letters.
        let font = Font::typed(21.3);
        let w = canvas.width_on_desktop("안녕", font);
        assert!((35..=50).contains(&w), "{w}");
        let (white, black) = ((255, 255, 255), (0, 0, 0));
        let darkest = |px: &[u8]| px.as_chunks::<4>().0.iter().map(|p| p[0].min(p[1]).min(p[2])).min().unwrap();
        // As large as the desktop has it: as the app draws it, letters as dark as their ink.
        let (px, sw, sh) = canvas.pictured(&wic, ((w, 28), (0.0, 0.0)), (1.0, 1.0), ("안녕", font), (black, white)).unwrap();
        assert_eq!((sw, sh, px.len()), (w, 28, w as usize * 28 * 4));
        assert!(darkest(&px) < 40, "{}", darkest(&px));
        assert_eq!(&px[..4], &[255, 255, 255, 255], "the ground at its corner");
        // In a picture of half its size (the guest's, of a large desktop): half as wide and high, and as soft as
        // that picture's letters (strokes thinner than its pixels: none as dark).
        let (half, hw, hh) = canvas.pictured(&wic, ((w, 28), (0.0, 0.0)), (0.5, 0.5), ("안녕", font), (black, white)).unwrap();
        assert_eq!((hw, hh), ((w as f64 / 2.0).round() as u32, 14));
        assert!(darkest(&half) > darkest(&px), "{} {}", darkest(&half), darkest(&px));
        // Never smaller than a pixel.
        assert_eq!(canvas.pictured(&wic, ((w, 28), (0.0, 0.0)), (0.0001, 0.0001), ("안녕", font), (black, white)).unwrap().1, 1);
        // Drawn further in: the letters begin there, and the columns before it are see-through (the picture's own
        // pixels there show: the end of the letter before the caret).
        let (moved, _, _) = canvas.pictured(&wic, ((w + 3, 28), (3.0, 0.0)), (1.0, 1.0), ("안녕", font), (black, white)).unwrap();
        let ink_from = |px: &[u8], width: u32| px.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] == 255 && p[0] < 128).map(|(i, _)| i as u32 % width).min().unwrap();
        assert_eq!(ink_from(&moved, w + 3), ink_from(&px, w) + 3);
        assert_eq!((&moved[..4], &moved[3 * 4..4 * 4]), (&[0, 0, 0, 0][..], &[255, 255, 255, 255][..]));
    }

    #[test]
    fn a_picture_larger_than_the_targets_bitmaps_is_kept_smaller() {
        assert_eq!((shrink_by(1920, 1080, 8192), shrink_by(8192, 8192, 8192), shrink_by(9000, 1000, 8192), shrink_by(1000, 16385, 8192)), (1, 1, 2, 3));
        assert_eq!((shrink_by(0, 0, 8192), shrink_by(100, 100, 0)), (1, 100), "never by nothing");
        // 5 x 3 pixels, each its own number, by 2: columns 0, 2, 4 of rows 0 and 2.
        let px: Vec<u8> = (0..15u8).flat_map(|i| [i, i, i, 0xff]).collect();
        let (less, w, h) = shrunk(&px, 5, 3, 2);
        assert_eq!((w, h), (3, 2));
        assert_eq!(less.as_chunks::<4>().0.iter().map(|p| p[0]).collect::<Vec<_>>(), [0, 2, 4, 10, 12, 14]);
        // What is kept fits: no side over the most.
        for (w, h, max) in [(9000, 1000, 8192), (16385, 16385, 8192), (8193, 1, 8192), (30000, 20000, 16384)] {
            let by = shrink_by(w, h, max);
            assert!((w as usize).div_ceil(by) <= max as usize && (h as usize).div_ceil(by) <= max as usize, "{w} x {h}");
        }
    }

    #[test]
    fn a_frame_line_lies_inside_its_rectangle() {
        let r = RECT { left: 10, top: 20, right: 110, bottom: 70 };
        // A stroke is centred on its path: half of it on each side.
        let p = inner(r, 4.0);
        assert_eq!((p.left, p.top, p.right, p.bottom), (12.0, 22.0, 108.0, 68.0));
        let p = inner(r, 1.0);
        assert_eq!((p.left, p.top, p.right, p.bottom), (10.5, 20.5, 109.5, 69.5));
    }

    #[test]
    fn a_group_in_a_group_is_moved_by_both() {
        let at = |m: (f32, (f32, f32)), p: (f32, f32)| (p.0 * m.0 + m.1.0, p.1 * m.0 + m.1.1);
        // Half as large about (100, 40): that point stays, one 20 right of it is 10 right of it.
        let half = about(0.5, (100.0, 40.0), (0.0, 0.0));
        assert_eq!((at(half, (100.0, 40.0)), at(half, (120.0, 60.0))), ((100.0, 40.0), (110.0, 50.0)));
        // Shifted only.
        assert_eq!(at(about(1.0, (7.0, 7.0), (3.0, -4.0)), (10.0, 10.0)), (13.0, 6.0));
        // The inner group's move first, then the outer's.
        let both = placed(about(1.0, (0.0, 0.0), (5.0, 0.0)), half);
        assert_eq!(at(both, (120.0, 60.0)), (115.0, 50.0));
        let m = matrix(both);
        assert_eq!((m.M11, m.M22, m.M31, m.M32), (0.5, 0.5, 55.0, 20.0));
    }

    #[test]
    fn a_shadow_is_made_of_enough_boxes_and_not_too_many() {
        assert_eq!((shadow_steps(0.0), shadow_steps(6.0), shadow_steps(9.0)), (6, 6, 6));
        assert_eq!((shadow_steps(14.0), shadow_steps(45.0), shadow_steps(60.0), shadow_steps(5000.0)), (10, 30, 40, 40));
        assert_eq!((shadow_steps(f32::NAN), shadow_steps(f32::INFINITY), shadow_steps(-3.0)), (6, 6, 6));
        // The parts the boxes have of the darkness add up to all of it.
        for steps in [6, 30, 40] {
            let all: f32 = (1..=steps).map(|i| 2.0 * (1.0 - (i as f32 - 0.5) / steps as f32) / steps as f32).sum();
            assert!((all - 1.0).abs() < 1e-4, "{steps}: {all}");
        }
    }

    #[test]
    fn hangul_is_found_in_runs() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(hangul_runs(&wide("조작 Ctrl+] 중")), [(0, 2), (10, 1)]);
        assert_eq!(hangul_runs(&wide("doppeldesk로 메모장")), [(10, 1), (12, 3)]);
        // Jamo by themselves count; Latin, digits, signs and an emoji (two units) do not.
        let smile = char::from_u32(0x1F600).unwrap();
        assert_eq!(hangul_runs(&wide(&format!("a{smile}ㅋㅋ1"))), [(3, 2)]);
        assert!(hangul_runs(&wide("1280×800 · Save…")).is_empty() && hangul_runs(&[]).is_empty());
    }

    #[test]
    fn a_dimmed_colour_is_greyer_and_half_as_bright() {
        // Grey stays grey, at half its brightness.
        assert_eq!(dimmed((200, 200, 200)), (100, 100, 100));
        assert_eq!(dimmed((0, 0, 0)), (0, 0, 0));
        // Red keeps three tenths of what makes it red: (0.2126 + 0.7874 * 0.3) * 255 / 2, and 0.2126 * 0.7 * 255 / 2.
        assert_eq!(dimmed((255, 0, 0)), (57, 19, 19));
        // Never brighter than half of white.
        let white = dimmed((255, 255, 255));
        assert!(white.0 == white.1 && white.1 == white.2 && (127..=128).contains(&white.0), "{white:?}");
    }
}
