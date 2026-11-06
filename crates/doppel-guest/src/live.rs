//! Frames for the terminal viewer (`doppel view`), next to the agent's requests and without using the inbox.
//! While the viewer's heartbeat in `view.json` keeps changing, the screen is captured up to four times a second,
//! and only a changed picture is encoded and written (`live.six`, then `live.json` to announce it).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::time::{Duration, Instant};

use doppel_proto::{LIVE_META_NAME, LIVE_NAME, Live, VIEW_NAME, decode_view};

use crate::{capture, sixel};

/// The viewer beats about once a second; after this long without a new beat it is taken to be gone.
const VIEWER_TIMEOUT: Duration = Duration::from_secs(3);
const FRAME_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
pub struct Viewer {
    beat: u64,
    alive_until: Option<Instant>,
    last_capture: Option<Instant>,
    last_hash: u64,
    frame: u64,
}

impl Viewer {
    pub fn tick(&mut self, dir: &Path, hidden: bool) {
        let Some(v) = crate::read_shared(&dir.join(VIEW_NAME)).and_then(|raw| decode_view(&raw)) else { return };
        let now = Instant::now();
        if v.beat != self.beat {
            self.beat = v.beat;
            self.alive_until = Some(now + VIEWER_TIMEOUT);
        }
        if self.alive_until.is_none_or(|t| now > t) || self.last_capture.is_some_and(|t| now - t < FRAME_INTERVAL) {
            return;
        }
        self.last_capture = Some(now);
        let Ok((sw, sh, px)) = capture::grab_screen(hidden) else { return };
        let (w, h) = sixel::fit(sw, sh, v.width.max(64), v.height.max(64));
        let small = sixel::resize(&px, sw, sh, w, h);
        let mut hasher = DefaultHasher::new();
        (w, h, &small).hash(&mut hasher);
        let hash = hasher.finish();
        if hash == self.last_hash {
            return; // nothing moved: the viewer keeps showing the last frame
        }
        let tmp = dir.join(format!(".tmp-{LIVE_NAME}"));
        if std::fs::write(&tmp, sixel::encode(&small, w, h)).is_err() || std::fs::rename(&tmp, dir.join(LIVE_NAME)).is_err() {
            return; // the viewer may be reading the old one; try again on the next tick
        }
        self.last_hash = hash;
        self.frame += 1;
        let meta = Live { frame: self.frame, width: w, height: h, screen_width: sw, screen_height: sh };
        crate::put(dir, LIVE_META_NAME, &serde_json::to_value(meta).unwrap_or_default());
    }
}
