//! Screen capture encoded as JPEG with WIC, which ships with Windows. In Windows Sandbox: GDI BitBlt of the whole
//! primary screen. On the hidden desktop nothing is composed on screen, so each window is drawn with PrintWindow
//! and stacked back to front.

use std::path::Path;
use std::time::Instant;

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateSolidBrush, DIB_RGB_COLORS, DeleteDC, DeleteObject, FillRect, GetDC, GetDIBits, HALFTONE, HBITMAP, HDC,
    ReleaseDC, SRCCOPY, SelectObject, SetStretchBltMode, StretchBlt,
};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic};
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
/// A window PrintWindow cannot draw at all (overlays without a GDI surface, such as the input indicator) comes
/// back entirely black and is left out.
fn grab_windows() -> windows::core::Result<(u32, u32, Vec<u8>)> {
    const PW_RENDERFULLCONTENT: PRINT_WINDOW_FLAGS = PRINT_WINDOW_FLAGS(2);
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let system_dpi = GetDpiForSystem();
        let screen = GetDC(None);
        let canvas = CreateCompatibleDC(Some(screen));
        SetStretchBltMode(canvas, HALFTONE);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(canvas, bmp.into());
        let brush = CreateSolidBrush(COLORREF(0x0030_2a24)); // BGR: a dark slate background
        FillRect(canvas, &RECT { left: 0, top: 0, right: w, bottom: h }, brush);
        let _ = DeleteObject(brush.into());
        for hwnd in crate::windows_list::visible(false).into_iter().rev() {
            if IsIconic(hwnd).as_bool() {
                continue;
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() || r.right <= r.left || r.bottom <= r.top {
                continue;
            }
            // The window rect includes the invisible resize border; only the visible frame is copied.
            let mut f = r;
            let _ = DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut f as *mut _ as _, size_of::<RECT>() as u32);
            let (ww, wh) = (r.right - r.left, r.bottom - r.top);
            let wdc = CreateCompatibleDC(Some(screen));
            let wbmp = CreateCompatibleBitmap(screen, ww, wh);
            let wold = SelectObject(wdc, wbmp.into());
            let printed = PrintWindow(hwnd, wdc, PW_RENDERFULLCONTENT).as_bool();
            SelectObject(wdc, wold);
            let blank = read_bitmap(wdc, wbmp, ww, wh).map_or(true, |px| px.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
            if printed && !blank {
                let wold = SelectObject(wdc, wbmp.into());
                let window_dpi = GetDpiForWindow(hwnd);
                let k = if window_dpi > 0 && window_dpi != system_dpi { window_dpi as f64 / system_dpi as f64 } else { 1.0 };
                let s = |v: i32| (v as f64 * k).round() as i32; // physical -> the window's own pixels
                let (fw, fh) = (f.right - f.left, f.bottom - f.top);
                if k == 1.0 {
                    let _ = BitBlt(canvas, f.left, f.top, fw, fh, Some(wdc), f.left - r.left, f.top - r.top, SRCCOPY);
                } else {
                    let _ = StretchBlt(canvas, f.left, f.top, fw, fh, Some(wdc), s(f.left - r.left), s(f.top - r.top), s(fw), s(fh), SRCCOPY);
                }
                SelectObject(wdc, wold);
            }
            let _ = DeleteObject(wbmp.into());
            let _ = DeleteDC(wdc);
        }
        SelectObject(canvas, old);
        let pixels = read_bitmap(canvas, bmp, w, h);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(canvas);
        ReleaseDC(None, screen);
        Ok((w as u32, h as u32, pixels?))
    }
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
    if hidden { grab_windows() } else { grab() }
}

/// `hidden`: compose from PrintWindow (hidden desktop) instead of copying the screen (Windows Sandbox).
pub fn screenshot_jpeg(path: &Path, scale: f64, quality: u8, hidden: bool) -> windows::core::Result<Shot> {
    let t0 = Instant::now();
    let (w, h, buf) = grab_screen(hidden)?;
    let t_capture_ms = t0.elapsed().as_millis();
    let (ow, oh) = if scale < 1.0 { (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1)) } else { (w, h) };
    let bytes = encode_jpeg(path, w, h, &buf, (ow, oh), quality)?;
    Ok(Shot { width: ow, height: oh, bytes, t_capture_ms, t_encode_ms: t0.elapsed().as_millis() - t_capture_ms })
}

/// A top-down BGRA picture as a JPEG file of `out` size (scaled down with Fant if smaller). Returns its size in bytes.
pub fn encode_jpeg(path: &Path, w: u32, h: u32, buf: &[u8], out: (u32, u32), quality: u8) -> windows::core::Result<u64> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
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
