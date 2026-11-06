//! Screen capture (GDI BitBlt of the whole primary screen) encoded as JPEG with WIC, which ships with Windows.

use std::path::Path;
use std::time::Instant;

use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA,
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
        let mut buf = vec![0u8; (w * h * 4) as usize];
        SelectObject(mem, old);
        let rows = GetDIBits(mem, bmp, 0, h as u32, Some(buf.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        blit?;
        if rows != h {
            return Err(windows::core::Error::from_thread());
        }
        Ok((w as u32, h as u32, buf))
    }
}

/// Capture, optionally downscale, and write a JPEG to `path`. COM must be initialised on this thread.
pub fn screenshot_jpeg(path: &Path, scale: f64, quality: u8) -> windows::core::Result<Shot> {
    let t0 = Instant::now();
    let (w, h, buf) = grab()?;
    let t_capture_ms = t0.elapsed().as_millis();
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let mut source: IWICBitmapSource = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, &buf)?.cast()?;
        let (mut ow, mut oh) = (w, h);
        if scale < 1.0 {
            (ow, oh) = (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1));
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
        let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
        Ok(Shot { width: ow, height: oh, bytes, t_capture_ms, t_encode_ms: t0.elapsed().as_millis() - t_capture_ms })
    }
}
