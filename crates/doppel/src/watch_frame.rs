//! The pictures the viewer keeps: a frame of the agent desktop as it was read (decoded from its JPEG), the backdrop
//! the person chose and its tint, the settings sheet's tiles, and the canvas slots they are drawn from.

use std::path::PathBuf;

use windows::Win32::Graphics::Imaging::{
    GUID_ContainerFormatJpeg, GUID_VendorMicrosoftBuiltIn, GUID_WICPixelFormat32bppBGRA, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};

use crate::watch_back as back;
use crate::watch_draw::{Pixels, Rgb};
use crate::watch_look as look;
use crate::watch_set::{self as set, Backdrop};

pub(crate) struct Frame {
    pub(crate) w: i32,
    pub(crate) h: i32,
    pub(crate) bgra: Vec<u8>,
    /// Which picture this is, counted from 1 as they are decoded: the canvas keeps the bitmap it made of it.
    pub(crate) n: u64,
}

/// The pictures decoded so far (`Frame::n`).
pub(crate) static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Frame {
    /// A picture that was just read: it has a number of its own.
    pub(crate) fn new(w: i32, h: i32, bgra: Vec<u8>) -> Frame {
        Frame { w, h, bgra, n: FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 }
    }

    pub(crate) fn pixels(&self) -> Pixels<'_> {
        Pixels { n: self.n, w: self.w, h: self.h, bgra: &self.bgra }
    }
}

/// The places the canvas keeps a picture in (`Canvas::picture`): the agent desktop's and the one that lies
/// under it, the backdrop, the tint of the window, and from SLOT_TILE on the backdrops of the settings sheet.
pub(crate) const SLOT_FRAME: usize = 0;
pub(crate) const SLOT_UNDER: usize = 1;
pub(crate) const SLOT_WALL: usize = 2;
pub(crate) const SLOT_TINT: usize = 3;
pub(crate) const SLOT_TILE: usize = 4;
/// (The backdrop before, and its tint, while another comes over them.)
pub(crate) const SLOT_WALL_WAS: usize = 12;
pub(crate) const SLOT_TINT_WAS: usize = 13;
pub(crate) const SLOT_WAITS: usize = 14;

/// The longest side of the backdrop as it is kept, of its small copy that tints the window, and of a tile
/// of the settings sheet.
pub(crate) const WALL_MAX: u32 = 2560;
pub(crate) const TINT_MAX: u32 = 160;
pub(crate) const TILE_MAX: u32 = 192;

/// What is drawn for the backdrop the person chose (`Backdrop`): behind the agent's windows, and as a tint
/// of the window's own parts. Nothing of it: the agent desktop is shown as it is.
#[derive(Default)]
pub(crate) struct Wall {
    /// A picture, and a small soft copy of it for the tint.
    pub(crate) picture: Option<Frame>,
    pub(crate) tint: Option<Frame>,
    /// Or a colour, when it is no picture.
    pub(crate) colour: Option<Rgb>,
}

impl Wall {
    /// Whether anything is drawn for it.
    pub(crate) fn shows(&self) -> bool {
        self.tint.is_some() || self.colour.is_some()
    }
}

/// Which tile of the settings sheet is `b`'s.
pub(crate) fn tile_of(b: &Backdrop) -> usize {
    match b {
        Backdrop::Auto => 0,
        Backdrop::Pel => 1,
        Backdrop::Builtin(i) => 2 + i,
        Backdrop::File(_) => 5,
        Backdrop::Colour(_) => 6,
        Backdrop::None => 7,
    }
}

/// What is drawn for `b`. A picture that cannot be read (it is gone, or no picture) is the wallpaper of this
/// PC; no wallpaper that is a picture, the colour of this PC's desktop.
pub(crate) fn wall_of(wic: &IWICImagingFactory, b: &Backdrop) -> Wall {
    match b {
        Backdrop::None => Wall::default(),
        Backdrop::Colour(c) => Wall { colour: Some(*c), ..Default::default() },
        Backdrop::Pel => match back::load_kept(wic, back::PEL_WALL, WALL_MAX) {
            Some((w, h, bgra)) => {
                let tint = back::load_kept(wic, back::PEL_WALL, TINT_MAX).map(|small| back::tint(&small, look::WIN)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
                Wall { picture: Some(Frame::new(w, h, bgra)), tint, colour: None }
            }
            None => wall_of(wic, &Backdrop::Auto),
        },
        _ => {
            for path in back::files_of(b) {
                if let Some((w, h, bgra)) = back::load(wic, &path, WALL_MAX) {
                    let tint = back::load(wic, &path, TINT_MAX).map(|small| back::tint(&small, look::WIN)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
                    return Wall { picture: Some(Frame::new(w, h, bgra)), tint, colour: None };
                }
            }
            Wall { colour: Some(back::desk_colour()), ..Default::default() }
        }
    }
}

/// The pictures of the settings sheet's tiles: the wallpaper, doppeldesk's own, three of Windows', and the file
/// that is chosen.
/// None where there is no such picture on this PC.
pub(crate) type Tiles = [Option<Frame>; 6];

pub(crate) fn tiles_of(wic: &IWICImagingFactory, b: &Backdrop) -> Tiles {
    let small = |path: Option<PathBuf>| path.and_then(|p| back::load(wic, &p, TILE_MAX)).map(|(w, h, bgra)| Frame::new(w, h, bgra));
    let file = match b {
        Backdrop::File(p) => Some(p.clone()),
        _ => None,
    };
    let own = back::load_kept(wic, back::PEL_WALL, TILE_MAX).map(|(w, h, bgra)| Frame::new(w, h, bgra));
    [small(back::wallpaper()), own, small(set::builtin_path(0)), small(set::builtin_path(1)), small(set::builtin_path(2)), small(file)]
}

/// The longest side of a picture that is shown (the biggest screens are 8K, 7680 wide).
pub(crate) const SIDE_MAX: u32 = 16384;
/// The most pixels of a picture that is shown: a little over 8K (7680 x 4320 is 33 million; 140 MB as BGRA).
/// SIDE_MAX alone lets a small file ask for 16384 x 16384, a gigabyte.
pub(crate) const PIXELS_MAX: u64 = 35_000_000;

/// Bytes of a `w` x `h` picture as BGRA, or None for one that is not shown: no width or height, a side past
/// SIDE_MAX or more pixels than PIXELS_MAX (what the file says its size is decides how much memory is asked for).
pub(crate) fn frame_len(w: u32, h: u32) -> Option<usize> {
    if w == 0 || h == 0 || w > SIDE_MAX || h > SIDE_MAX || w as u64 * h as u64 > PIXELS_MAX {
        return None;
    }
    (w as usize).checked_mul(h as usize)?.checked_mul(4)
}

/// A frame's file, read.
pub(crate) enum Decoded {
    Frame(Frame),
    /// Not there or not readable just now (a frame is announced a moment before its file is in place): try again.
    NotYet,
    /// Read, and not a picture that is shown (too big a file, not a JPEG, no size or too big a size): it never
    /// becomes one, so it is not read again.
    Refused,
}

pub(crate) fn decode(wic: &IWICImagingFactory, path: &std::path::Path) -> Decoded {
    // The file is the agent desktop's (a Sandbox guest can write anything there): read up to a limit, given to
    // the JPEG decoder only (not to whichever codec of this PC claims the file), and no bigger than a screen.
    match doppel_proto::read_capped(path, doppel_proto::PICTURE_MAX) {
        Ok(raw) => decode_jpeg(wic, &raw).map_or(Decoded::Refused, Decoded::Frame),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Decoded::Refused,
        Err(_) => Decoded::NotYet,
    }
}

pub(crate) fn decode_jpeg(wic: &IWICImagingFactory, raw: &[u8]) -> Option<Frame> {
    unsafe {
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(raw).ok()?;
        // Windows' own JPEG decoder before any other that is installed for JPEG (the vendor is a preference).
        let dec = wic.CreateDecoder(&GUID_ContainerFormatJpeg, &GUID_VendorMicrosoftBuiltIn).ok()?;
        dec.Initialize(&stream, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        let len = frame_len(w, h)?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0u8; len];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut bgra).ok()?;
        Some(Frame::new(w as i32, h as i32, bgra))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};

    #[test]
    fn a_picture_has_a_size_that_can_be_shown() {
        assert_eq!(frame_len(1920, 1200), Some(1920 * 1200 * 4));
        assert_eq!(frame_len(7680, 4320), Some(7680 * 4320 * 4), "8K");
        assert_eq!(frame_len(SIDE_MAX, 2000), Some(SIDE_MAX as usize * 2000 * 4), "a long strip of screens");
        // Nothing to show, or more than any screen: w * h * 4 wrapped to 0 in 32 bits for 32768 x 32768; each side
        // allowed but a gigabyte together.
        for (w, h) in [(0, 10), (10, 0), (32768, 32768), (SIDE_MAX + 1, 1), (1, SIDE_MAX + 1), (u32::MAX, u32::MAX), (SIDE_MAX, SIDE_MAX), (8192, 8192), (7000, 5001)] {
            assert_eq!(frame_len(w, h), None, "{w}x{h}");
        }
    }

    #[test]
    fn only_a_jpeg_is_decoded() {
        let wic: IWICImagingFactory = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap()
        };
        let path = std::env::temp_dir().join(format!("doppel-decode-{}.jpg", std::process::id()));
        // A 1x1 BMP (a codec every Windows has) under a .jpg name: not a JPEG, not decoded.
        let mut bmp = vec![b'B', b'M', 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0];
        bmp.resize(54, 0);
        bmp.extend([0, 0, 255, 0]);
        std::fs::write(&path, &bmp).unwrap();
        assert!(matches!(decode(&wic, &path), Decoded::Refused));
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(matches!(decode(&wic, &path), Decoded::Refused));
        // Not there (yet): tried again, not refused.
        let _ = std::fs::remove_file(&path);
        assert!(matches!(decode(&wic, &path), Decoded::NotYet));
    }
}
