//! What `doppel watch` draws with: Direct2D shapes and pictures, DirectWrite text, on the window's own render
//! target. Coordinates are window pixels (the target's DPI is set to 96, so one unit is one pixel); colours are
//! (r, g, b) with an opacity from 0 to 1.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1PathGeometry,
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;
use windows::core::HSTRING;

pub type Rgb = (u8, u8, u8);

/// A font: its size (the em, in pixels) and weight (400 normal, 600 semibold).
#[derive(Clone, Copy, PartialEq)]
pub struct Font {
    pub size: f32,
    pub weight: i32,
}

const FAMILY: &str = "Malgun Gothic";

pub struct Canvas {
    d2d: ID2D1Factory,
    dw: IDWriteFactory,
    target: Option<ID2D1HwndRenderTarget>,
    /// The picture last shown, as a bitmap of the target, and which one it is (`Frame::n`).
    picture: Option<(u64, ID2D1Bitmap)>,
}

fn rect(r: RECT) -> D2D_RECT_F {
    D2D_RECT_F { left: r.left as f32, top: r.top as f32, right: r.right as f32, bottom: r.bottom as f32 }
}

/// The rectangle a line of `width` is drawn along so that it covers the outermost `width` pixels inside `r`
/// (Direct2D centres a stroke on its path).
fn inner(r: RECT, width: f32) -> D2D_RECT_F {
    let h = width / 2.0;
    D2D_RECT_F { left: r.left as f32 + h, top: r.top as f32 + h, right: r.right as f32 - h, bottom: r.bottom as f32 - h }
}

impl Canvas {
    pub fn new() -> windows::core::Result<Canvas> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Canvas { d2d, dw, target: None, picture: None })
        }
    }

    /// Start a paint of the window's `w` x `h` client area. False when there is nothing to draw on; then
    /// nothing else may be called until the next `begin`.
    pub fn begin(&mut self, hwnd: HWND, w: i32, h: i32) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        let size = D2D_SIZE_U { width: w as u32, height: h as u32 };
        unsafe {
            if self.target.is_none() {
                // 96 DPI: this window lays itself out in pixels.
                let props = D2D1_RENDER_TARGET_PROPERTIES { dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                let of = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd, pixelSize: size, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
                self.target = self.d2d.CreateHwndRenderTarget(&props, &of).ok();
                self.picture = None; // a bitmap belongs to the target it was made for
            }
            let Some(t) = &self.target else { return false };
            let now = t.GetPixelSize();
            if (now.width, now.height) != (size.width, size.height) && t.Resize(&size).is_err() {
                self.target = None;
                self.picture = None;
                return false;
            }
            t.BeginDraw();
        }
        true
    }

    /// End the paint: Ok when it is on the window. A target the system took back (the display driver was
    /// restarted, the session changed) is made anew at the next `begin`: Err(true) then, so the caller asks for
    /// another paint; Err(false) for any other failure.
    pub fn end(&mut self) -> Result<(), bool> {
        let Some(t) = &self.target else { return Err(false) };
        unsafe { t.EndDraw(None, None) }.map_err(|e| {
            self.target = None;
            self.picture = None;
            e.code() == D2DERR_RECREATE_TARGET
        })
    }

    fn brush(&self, c: Rgb, a: f32) -> Option<(&ID2D1HwndRenderTarget, ID2D1SolidColorBrush)> {
        let t = self.target.as_ref()?;
        let colour = D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: a.clamp(0.0, 1.0) };
        Some((t, unsafe { t.CreateSolidColorBrush(&colour, None) }.ok()?))
    }

    pub fn clear(&self, c: Rgb) {
        if let Some(t) = &self.target {
            unsafe { t.Clear(Some(&D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: 1.0 })) };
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

    pub fn ring(&self, centre: (i32, i32), radius: f32, width: f32, c: Rgb, a: f32) {
        if let Some((t, b)) = self.brush(c, a) {
            let e = D2D1_ELLIPSE { point: Vector2 { X: centre.0 as f32, Y: centre.1 as f32 }, radiusX: radius, radiusY: radius };
            unsafe { t.DrawEllipse(&e, &b, width, None) };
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

    /// A closed shape, filled, with an outline `width` wide.
    pub fn polygon(&self, points: &[(f32, f32)], fill: Rgb, outline: Rgb, width: f32, a: f32) {
        if let (Some((t, inside)), Some((_, edge)), Some(shape)) = (self.brush(fill, a), self.brush(outline, a), self.path(points, true)) {
            unsafe {
                t.FillGeometry(&shape, &inside, None);
                t.DrawGeometry(&shape, &edge, width, None);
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

    /// One line of text laid out in a box `w` x `h`: cut with an ellipsis when it is longer, centred up and
    /// down, and across too when `centre`.
    fn layout(&self, s: &str, font: Font, w: f32, h: f32, centre: bool) -> Option<IDWriteTextLayout> {
        unsafe {
            let format = self
                .dw
                .CreateTextFormat(&HSTRING::from(FAMILY), None, DWRITE_FONT_WEIGHT(font.weight), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, font.size, &HSTRING::from("ko-kr"))
                .ok()?;
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if centre {
                let _ = format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
            }
            let dots = self.dw.CreateEllipsisTrimmingSign(&format).ok();
            let _ = format.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, dots.as_ref());
            let wide: Vec<u16> = s.encode_utf16().collect();
            self.dw.CreateTextLayout(&wide, &format, w.max(0.0), h.max(0.0)).ok()
        }
    }

    /// One line of text in `r` (see `layout`).
    pub fn text(&self, r: RECT, s: &str, font: Font, c: Rgb, centre: bool) {
        let Some((t, b)) = self.brush(c, 1.0) else { return };
        let Some(layout) = self.layout(s, font, (r.right - r.left) as f32, (r.bottom - r.top) as f32, centre) else { return };
        unsafe { t.DrawTextLayout(Vector2 { X: r.left as f32, Y: r.top as f32 }, &layout, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP) };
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

    /// The picture `bgra` (`w` x `h`, top-down) in `at`. `n` names the picture: its bitmap is made once and
    /// kept until another picture is shown. False when it could not be drawn.
    pub fn picture(&mut self, n: u64, w: i32, h: i32, bgra: &[u8], at: RECT) -> bool {
        let Some(t) = &self.target else { return false };
        if w <= 0 || h <= 0 || bgra.len() < w as usize * h as usize * 4 {
            return false;
        }
        if self.picture.as_ref().is_none_or(|(kept, _)| *kept != n) {
            let props = D2D1_BITMAP_PROPERTIES {
                // The alpha byte of a decoded JPEG says nothing: the picture is opaque.
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let size = D2D_SIZE_U { width: w as u32, height: h as u32 };
            self.picture = unsafe { t.CreateBitmap(size, Some(bgra.as_ptr().cast()), w as u32 * 4, &props) }.ok().map(|b| (n, b));
        }
        let Some((_, bitmap)) = &self.picture else { return false };
        unsafe { t.DrawBitmap(bitmap, Some(&rect(at)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_line_lies_inside_its_rectangle() {
        let r = RECT { left: 10, top: 20, right: 110, bottom: 70 };
        // A stroke is centred on its path: half of it on each side.
        let p = inner(r, 4.0);
        assert_eq!((p.left, p.top, p.right, p.bottom), (12.0, 22.0, 108.0, 68.0));
        let p = inner(r, 1.0);
        assert_eq!((p.left, p.top, p.right, p.bottom), (10.5, 20.5, 109.5, 69.5));
    }
}
