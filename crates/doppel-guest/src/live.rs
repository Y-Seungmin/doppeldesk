//! Frames for the viewers (`doppel view` in a terminal, `doppel watch` in a window), next to the agent's requests and
//! without using the inbox. While a viewer's heartbeat in `view.json` keeps changing, the screen is captured (Sixel
//! up to 4 times a second, JPEG up to 10) and only a changed picture is encoded and written (`live.six` or
//! `live.jpg`, then `live.json` to announce it). `live.json` also carries the last action, for the pointer a viewer
//! draws, and is rewritten when only that changed.

use std::cell::RefCell;

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant};

use doppel_proto::{LIVE_JPEG_NAME, LIVE_META_NAME, LIVE_NAME, LastAction, Live, VIEW_NAME, decode_view};

use crate::{capture, sixel};

/// The viewer beats about once a second; after this long without a new beat it is taken to be gone.
const VIEWER_TIMEOUT: Duration = Duration::from_secs(3);
const FRAME_INTERVAL: Duration = Duration::from_millis(250);
const JPEG_INTERVAL: Duration = Duration::from_millis(100);
const JPEG_QUALITY: u8 = 82;

thread_local! {
    static LAST: RefCell<LastAction> = RefCell::new(LastAction::default());
}

/// Remember an action for the viewers. Called by every input path, the agent's and the person's at the viewer.
pub fn note(kind: &str, at: Option<(i32, i32)>, text: &str) {
    LAST.with_borrow_mut(|a| {
        *a = LastAction { n: a.n + 1, kind: kind.into(), x: at.map(|p| p.0), y: at.map(|p| p.1), text: text.chars().take(120).collect() };
    });
}

#[derive(Default)]
pub struct Viewer {
    beat: u64,
    alive_until: Option<Instant>,
    last_capture: Option<Instant>,
    last_hash: u64,
    frame: u64,
    meta: Live,
}

impl Viewer {
    pub fn tick(&mut self, dir: &Path, hidden: bool) {
        let Some(v) = crate::read_shared(&dir.join(VIEW_NAME)).and_then(|raw| decode_view(&raw)) else { return };
        let now = Instant::now();
        if v.beat != self.beat {
            self.beat = v.beat;
            self.alive_until = Some(now + VIEWER_TIMEOUT);
        }
        if self.alive_until.is_none_or(|t| now > t) {
            return;
        }
        let action = LAST.with_borrow(|a| (a.n > 0).then(|| a.clone()));
        if action != self.meta.action && self.frame > 0 {
            self.meta.action = action.clone();
            self.write_meta(dir); // the pointer moves before the next picture is ready
        }
        let interval = if v.jpeg { JPEG_INTERVAL } else { FRAME_INTERVAL };
        if self.last_capture.is_some_and(|t| now - t < interval) {
            return;
        }
        self.last_capture = Some(now);
        let Ok((sw, sh, px)) = capture::grab_screen(hidden) else { return };
        let (w, h) = sixel::fit(sw, sh, v.width.max(64), v.height.max(64));
        let mut hasher = DefaultHasher::new();
        (w, h, v.jpeg).hash(&mut hasher);
        if v.jpeg {
            px.hash(&mut hasher);
        }
        let small = (!v.jpeg).then(|| sixel::resize(&px, sw, sh, w, h));
        if let Some(s) = &small {
            s.hash(&mut hasher);
        }
        let hash = hasher.finish();
        if hash == self.last_hash {
            return; // nothing moved: the viewer keeps showing the last frame
        }
        let (name, written) = match &small {
            Some(s) => {
                let tmp = dir.join(format!(".tmp-{LIVE_NAME}"));
                (LIVE_NAME, std::fs::write(&tmp, sixel::encode(s, w, h)).is_ok() && std::fs::rename(&tmp, dir.join(LIVE_NAME)).is_ok())
            }
            None => {
                let tmp = dir.join(format!(".tmp-{LIVE_JPEG_NAME}"));
                let ok = capture::encode_jpeg(&tmp, sw, sh, &px, (w, h), JPEG_QUALITY).is_ok();
                (LIVE_JPEG_NAME, ok && std::fs::rename(&tmp, dir.join(LIVE_JPEG_NAME)).is_ok())
            }
        };
        if !written {
            let _ = name;
            return; // the viewer may be reading the old one; try again on the next tick
        }
        self.last_hash = hash;
        self.frame += 1;
        self.meta = Live { frame: self.frame, width: w, height: h, screen_width: sw, screen_height: sh, jpeg: v.jpeg, action };
        self.write_meta(dir);
    }

    fn write_meta(&self, dir: &Path) {
        crate::put(dir, LIVE_META_NAME, &serde_json::to_value(&self.meta).unwrap_or_default());
    }
}
