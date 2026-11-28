//! The pictures `doppel watch` draws behind the agent's windows: read from this PC's own files (the Windows
//! wallpaper, one of Windows' pictures, a file the person picked), never from the agent desktop's.

use crate::watch_draw::Rgb;
use crate::watch_set::{Backdrop, builtin_path};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Gdi::{COLOR_BACKGROUND, GetSysColor};
use windows::Win32::Graphics::Imaging::{
    GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::HSTRING;

/// The largest file read as a backdrop, and the longest side of a picture that is taken at all.
const FILE_MAX: u64 = 64 << 20;
const SIDE_MAX: u32 = 16384;

/// A picture as pixels: its width, its height, and top-down BGRA.
pub type Picture = (i32, i32, Vec<u8>);

/// The wallpaper of this Windows desktop, when it is a picture.
pub fn wallpaper() -> Option<PathBuf> {
    let mut buf = [0u16; 520];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, Some(buf.as_mut_ptr().cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    (len > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

/// The colour of this Windows desktop where no wallpaper covers it.
pub fn desk_colour() -> Rgb {
    let c = unsafe { GetSysColor(COLOR_BACKGROUND) }; // 0x00bbggrr
    (c as u8, (c >> 8) as u8, (c >> 16) as u8)
}

/// doppeldesk's own pictures, kept in the program: the backdrop, and what is behind the screen that waits
/// for a session.
pub const PEL_WALL: &[u8] = include_bytes!("../assets/pel-wall.png");
pub const PEL_WAITS: &[u8] = include_bytes!("../assets/pel-empty.png");

/// The files a backdrop may be drawn from, the first of them that is a picture: its own, then the wallpaper
/// (a picked picture that is gone, or is no picture any more, is the wallpaper again). None for a backdrop
/// that is no picture.
pub fn files_of(b: &Backdrop) -> Vec<PathBuf> {
    let own = match b {
        Backdrop::Auto | Backdrop::Pel => None,
        Backdrop::Builtin(i) => builtin_path(*i),
        Backdrop::File(p) => Some(p.clone()),
        Backdrop::Colour(_) | Backdrop::None => return Vec::new(),
    };
    own.into_iter().chain(wallpaper()).collect()
}

/// How large a picture `w` x `h` is kept when its longer side may be `most`: never larger than it is.
pub fn fitted(w: u32, h: u32, most: u32) -> (u32, u32) {
    let long = w.max(h).max(1);
    if long <= most {
        return (w.max(1), h.max(1));
    }
    let part = |v: u32| ((v as u64 * most as u64 + long as u64 / 2) / long as u64).max(1) as u32;
    (part(w), part(h))
}

/// A picture of this PC as pixels, its longer side `most` at most (scaled down smoothly). None: not a picture
/// this Windows reads, too big a file, or of no size.
pub fn load(wic: &IWICImagingFactory, path: &Path, most: u32) -> Option<Picture> {
    if std::fs::metadata(path).ok()?.len() > FILE_MAX {
        return None;
    }
    let dec = unsafe { wic.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand) }.ok()?;
    decoded(wic, &dec, most)
}

/// A picture kept in the program (`PEL_WALL`...), as pixels, its longer side `most` at most.
pub fn load_kept(wic: &IWICImagingFactory, bytes: &'static [u8], most: u32) -> Option<Picture> {
    unsafe {
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let dec = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        decoded(wic, &dec, most)
    }
}

fn decoded(wic: &IWICImagingFactory, dec: &windows::Win32::Graphics::Imaging::IWICBitmapDecoder, most: u32) -> Option<Picture> {
    unsafe {
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w > SIDE_MAX || h > SIDE_MAX {
            return None;
        }
        let (tw, th) = fitted(w, h, most.max(1));
        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0u8; tw as usize * th as usize * 4];
        conv.CopyPixels(std::ptr::null(), tw * 4, &mut bgra).ok()?;
        Some((tw as i32, th as i32, bgra))
    }
}

/// Where a picture `pw` x `ph` lies so that it covers a place `w` x `h` from its middle, its shape kept:
/// left, top, right, bottom, in the place's own measure (from 0, 0).
pub fn cover(pw: f64, ph: f64, w: f64, h: f64) -> [f64; 4] {
    if pw <= 0.0 || ph <= 0.0 || w <= 0.0 || h <= 0.0 || !(pw + ph + w + h).is_finite() {
        return [0.0, 0.0, w.max(0.0), h.max(0.0)];
    }
    let s = (w / pw).max(h / ph);
    let (cw, ch) = (pw * s, ph * s);
    [(w - cw) / 2.0, (h - ch) / 2.0, (w + cw) / 2.0, (h + ch) / 2.0]
}

/// More colour, as the mockup's chrome has of its backdrop (CSS saturate): each pixel `by` times as far from
/// its own grey.
pub fn saturate(bgra: &mut [u8], by: f32) {
    for p in bgra.as_chunks_mut::<4>().0 {
        let (b, g, r) = (p[0] as f32, p[1] as f32, p[2] as f32);
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let far = |v: f32| (grey + (v - grey) * by).round().clamp(0.0, 255.0) as u8;
        (p[0], p[1], p[2]) = (far(b), far(g), far(r));
    }
}

/// Each pixel of a `w` x `h` picture becomes the mean of those up to `radius` from it, across and then down
/// (a picture's edge goes on beyond it). Done three times it is close to a soft (Gaussian) blur.
pub fn blur(bgra: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 || bgra.len() < w * h * 4 {
        return;
    }
    let mut out = vec![0u8; w * h * 4];
    // Along lines of `n` pixels that are `step` apart, `lines` of them beginning `next` apart.
    let pass = |from: &[u8], to: &mut [u8], n: usize, step: usize, lines: usize, next: usize| {
        for line in 0..lines {
            for c in 0..3 {
                let at = |i: isize| from[line * next + i.clamp(0, n as isize - 1) as usize * step + c] as u32;
                let mut sum: u32 = (-(radius as isize)..=radius as isize).map(at).sum();
                for i in 0..n as isize {
                    to[line * next + i as usize * step + c] = ((sum + radius as u32) / (2 * radius as u32 + 1)) as u8;
                    sum = sum + at(i + radius as isize + 1) - at(i - radius as isize);
                }
            }
        }
    };
    pass(bgra, &mut out, w, 4, h, w * 4);
    pass(&out, bgra, h, w * 4, w, 4);
}

/// How much more colour the tint of the window has than its backdrop, and how much of the tint shows
/// through the window's own colour.
pub const TINT_COLOUR: f32 = 1.3;
pub const TINT: f32 = 0.55;

/// `ground` with the tint of `c` on it.
pub fn tinted(ground: Rgb, (r, g, b): Rgb) -> Rgb {
    let mut px = [b, g, r, 0xff];
    saturate(&mut px, TINT_COLOUR);
    let of = |g: u8, t: u8| (g as f32 + (t as f32 - g as f32) * TINT).round() as u8;
    (of(ground.0, px[2]), of(ground.1, px[1]), of(ground.2, px[0]))
}

/// What the window's own parts are tinted with (the mockup: the backdrop over the whole window, blurred 60
/// and with 1.3 times its colour, 55 parts in a hundred of it on the window's colour `ground`): a small copy
/// of `picture`, made so once.
pub fn tint((w, h, bgra): &Picture, ground: Rgb) -> Picture {
    let mut small = bgra.clone();
    // Three passes of 15 pixels across a picture some 160 wide: as soft as a blur of 60 in a window of 1280.
    for _ in 0..3 {
        blur(&mut small, *w as usize, *h as usize, 7);
    }
    for p in small.as_chunks_mut::<4>().0 {
        let (r, g, b) = tinted(ground, (p[2], p[1], p[0]));
        (p[0], p[1], p[2]) = (b, g, r);
    }
    (*w, *h, small)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_kept_no_larger_than_asked_and_covers_its_place() {
        assert_eq!(fitted(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fitted(800, 600, 1920), (800, 600), "never made larger");
        assert_eq!(fitted(1000, 3000, 32), (11, 32));
        assert_eq!(fitted(16384, 1, 32), (32, 1), "a side is a pixel at least");
        assert_eq!(fitted(0, 0, 32), (1, 1));
        // A picture wider than its place: its height fits, its sides are cut the same amount.
        assert_eq!(cover(200.0, 100.0, 100.0, 100.0), [-50.0, 0.0, 150.0, 100.0]);
        assert_eq!(cover(100.0, 200.0, 100.0, 100.0), [0.0, -50.0, 100.0, 150.0]);
        assert_eq!(cover(1920.0, 1200.0, 960.0, 600.0), [0.0, 0.0, 960.0, 600.0]);
        assert_eq!(cover(0.0, 5.0, 960.0, 600.0), [0.0, 0.0, 960.0, 600.0]);
        assert_eq!(cover(f64::NAN, 5.0, 960.0, 600.0), [0.0, 0.0, 960.0, 600.0]);
    }

    #[test]
    fn colour_is_made_stronger_round_its_grey() {
        let mut px = [10u8, 200, 100, 255, 128, 128, 128, 255];
        saturate(&mut px, 1.3);
        assert!(px[0] < 10 && px[1] > 200, "{px:?}");
        assert_eq!(px[4..7], [128, 128, 128], "grey stays grey");
        assert_eq!((px[3], px[7]), (255, 255));
    }

    #[test]
    fn a_blur_spreads_a_point_and_keeps_what_is_even() {
        // One bright pixel in the middle of 5 x 5: after a pass of 1 it is a ninth, on the 3 x 3 round it.
        let mut px = vec![0u8; 5 * 5 * 4];
        px[(2 * 5 + 2) * 4..(2 * 5 + 2) * 4 + 3].fill(180);
        blur(&mut px, 5, 5, 1);
        let at = |x: usize, y: usize| px[(y * 5 + x) * 4];
        assert_eq!((at(2, 2), at(1, 1), at(3, 2), at(0, 2), at(2, 4)), (20, 20, 20, 0, 0));
        // An even colour stays what it is, up to its edges (the edge goes on beyond the picture).
        let mut even = [77u8, 150, 9, 255].repeat(4 * 3);
        blur(&mut even, 4, 3, 7);
        assert!(even.as_chunks::<4>().0.iter().all(|p| p[..3] == [77, 150, 9]), "{even:?}");
        // Nothing to blur, or not the picture it is said to be: left as it is.
        let mut none: Vec<u8> = vec![1, 2, 3, 4];
        blur(&mut none, 1, 1, 0);
        blur(&mut none, 2, 2, 3);
        assert_eq!(none, [1, 2, 3, 4]);
        // The tint of a grey on a ground: 55 parts of the grey, 45 of the ground; a colour, with more of itself.
        assert_eq!(tinted((20, 20, 20), (120, 120, 120)), (75, 75, 75));
        let red = tinted((0, 0, 0), (200, 100, 100));
        assert!(red.0 > 110 && red.1 < 55 && red.1 == red.2, "{red:?}");
        let (w, h, soft) = tint(&(2, 1, vec![120, 120, 120, 255, 120, 120, 120, 255]), (20, 20, 20));
        assert_eq!((w, h, &soft[..3], &soft[4..7]), (2, 1, &[75u8, 75, 75][..], &[75u8, 75, 75][..]));
    }

    #[test]
    fn a_backdrop_that_is_no_picture_has_no_file() {
        assert!(files_of(&Backdrop::None).is_empty() && files_of(&Backdrop::Colour((1, 2, 3))).is_empty());
        // A picked file comes first, whether it is there or not (it is tried); then whatever the wallpaper is.
        let picked = PathBuf::from(r"C:\no\such\picture.png");
        let files = files_of(&Backdrop::File(picked.clone()));
        assert_eq!(files.first(), Some(&picked));
        assert_eq!(files[1..], files_of(&Backdrop::Auto)[..]);
        assert!(files_of(&Backdrop::Builtin(0)).first().is_some_and(|p| p.ends_with(r"ThemeA\img20.jpg")));
        // doppeldesk's own picture is no file: should it not be read, the wallpaper.
        assert_eq!(files_of(&Backdrop::Pel), files_of(&Backdrop::Auto));
    }
}
