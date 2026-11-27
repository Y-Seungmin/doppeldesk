//! BGRA screen picture -> Sixel, for the terminal viewer (Windows Terminal 1.22+ and other Sixel terminals).
//! A fixed 6x6x6 colour cube keeps it fast and simple: no palette search, no dithering. Good enough to watch an
//! agent work; the agent itself gets JPEG screenshots at full quality.

use std::fmt::Write;

/// Nearest-neighbour downscale of a top-down BGRA picture into `w` x `h`.
pub fn resize(src: &[u8], sw: u32, sh: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let sy = (y as u64 * sh as u64 / h as u64) as u32;
        for x in 0..w {
            let sx = (x as u64 * sw as u64 / w as u64) as u32;
            let s = ((sy * sw + sx) * 4) as usize;
            let d = ((y * w + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Size that fits `sw` x `sh` inside `max_w` x `max_h` without growing it, keeping the aspect ratio.
pub fn fit(sw: u32, sh: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let k = (max_w as f64 / sw as f64).min(max_h as f64 / sh as f64).min(1.0);
    (((sw as f64 * k) as u32).max(1), ((sh as f64 * k) as u32).max(1))
}

fn level(c: u8) -> usize {
    (c as usize * 5 + 127) / 255
}

/// Encode a top-down BGRA picture. Rows go in bands of six; each colour in a band is one run-length-coded pass.
pub fn encode(bgra: &[u8], w: u32, h: u32) -> String {
    let (w, h) = (w as usize, h as usize);
    let index: Vec<u8> = bgra.as_chunks::<4>().0.iter().map(|p| (level(p[2]) * 36 + level(p[1]) * 6 + level(p[0])) as u8).collect();
    let mut out = String::with_capacity(w * h / 2);
    // P2=1: pixels a pass leaves out keep what is on screen; every pixel is drawn by some pass anyway.
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    for i in 0..216 {
        let (r, g, b) = (i / 36, i / 6 % 6, i % 6);
        let _ = write!(out, "#{i};2;{};{};{}", r * 20, g * 20, b * 20);
    }
    let mut used = [false; 216];
    let mut row = vec![0u8; w];
    for band in (0..h).step_by(6) {
        let rows = (h - band).min(6);
        used.fill(false);
        for y in band..band + rows {
            for &c in &index[y * w..(y + 1) * w] {
                used[c as usize] = true;
            }
        }
        let mut first = true;
        for color in (0..216).filter(|&c| used[c]) {
            for (x, bits) in row.iter_mut().enumerate() {
                *bits = (0..rows).fold(0, |acc, dy| acc | (((index[(band + dy) * w + x] as usize == color) as u8) << dy));
            }
            if !first {
                out.push('$'); // back to the start of the band for the next colour
            }
            first = false;
            let _ = write!(out, "#{color}");
            let mut x = 0;
            while x < w {
                let bits = row[x];
                let run = row[x..].iter().take_while(|&&b| b == bits).count();
                let ch = (63 + bits) as char;
                if run > 3 {
                    let _ = write!(out, "!{run}{ch}");
                } else {
                    (0..run).for_each(|_| out.push(ch));
                }
                x += run;
            }
        }
        out.push('-'); // next band
    }
    out.push_str("\x1b\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_by_seven_picture() {
        // 2 x 7: all red except one blue pixel at (1, 6), which lands in the second band.
        let mut px = [0u8, 0, 255, 255].repeat(14);
        px[13 * 4..13 * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        let s = encode(&px, 2, 7);
        assert!(s.starts_with("\x1bP0;1;0q\"1;1;2;7") && s.ends_with("-\x1b\\"));
        assert!(doppel_proto::sixel_ok(s.as_bytes()), "what this encoder writes is what the viewer accepts");
        // A bigger one with every colour and long runs.
        let px: Vec<u8> = (0..64 * 30).flat_map(|i| [(i * 7 % 256) as u8, (i / 64 * 9 % 256) as u8, (i % 64 * 4) as u8, 255]).collect();
        assert!(doppel_proto::sixel_ok(encode(&px, 64, 30).as_bytes()));
        let red = 5 * 36;
        // Band 1: red fills all six rows of both columns ('~' = 63 + 0b111111).
        assert!(s.contains(&format!("#{red}~~-")), "{s}");
        // Band 2: one row; red in column 0 only, blue in column 1 only.
        assert!(s.contains(&format!("#5?@$#{red}@?-")), "{s}"); // colours go in index order: blue (5) first
    }

    #[test]
    fn fit_keeps_aspect_and_never_grows() {
        assert_eq!(fit(1920, 1200, 960, 900), (960, 600));
        assert_eq!(fit(1920, 1200, 2000, 300), (480, 300));
        assert_eq!(fit(800, 600, 4000, 4000), (800, 600));
    }

    #[test]
    fn resize_picks_nearest_pixels() {
        let px: Vec<u8> = (0..4u8).flat_map(|i| [i, i, i, 255]).collect(); // 2 x 2
        assert_eq!(resize(&px, 2, 2, 1, 1), vec![0, 0, 0, 255]);
        assert_eq!(resize(&px, 2, 2, 4, 2)[..8], [0, 0, 0, 255, 0, 0, 0, 255]);
    }
}
