//! Host side of the mailbox in `doppel-proto`, shared by both backends.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use doppel_proto::{
    Action, CTL_NAME, Control, INBOX_NAME, Request, Response, VIEW_NAME, View, empty_inbox, encode_control, encode_inbox,
    encode_view, response_name,
};

pub struct Mailbox {
    dir: PathBuf,
    seq: u64,
}

impl Mailbox {
    /// Empties `dir` and writes the idle inbox, which must exist before the guest starts.
    pub fn create(dir: PathBuf) -> Result<Self, String> {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join(INBOX_NAME), empty_inbox()).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(VIEW_NAME), encode_view(&View::default())).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(CTL_NAME), encode_control(&Control::default())?).map_err(|e| e.to_string())?;
        Ok(Mailbox { dir, seq: 0 })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// One request at a time (the caller holds the session lock).
    pub async fn request(&mut self, action: Action, timeout: Duration) -> Result<Response, String> {
        self.seq += 1;
        let raw = encode_inbox(&Request { seq: self.seq, action })?;
        write_in_place(&self.dir.join(INBOX_NAME), &raw).map_err(|e| format!("inbox: {e}"))?;
        let res = self.dir.join(response_name(self.seq));
        let t0 = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(&res) {
                let _ = std::fs::remove_file(&res);
                let r: Response = serde_json::from_str(&text).map_err(|e| format!("bad reply: {e}"))?;
                return if r.ok { Ok(r) } else { Err(r.error.unwrap_or_else(|| "guest error".into())) };
            }
            if t0.elapsed() > timeout {
                return Err(format!("no reply from the agent desktop within {} s", timeout.as_secs()));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub fn take_file(&self, name: &str) -> Result<Vec<u8>, String> {
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(format!("unexpected file name from guest: {name}"));
        }
        let path = self.dir.join(name);
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&path);
        Ok(bytes)
    }
}

/// Overwrite the existing file from offset 0 without truncating or replacing it (see doppel-proto).
/// The viewer writes `view.json` this way too.
pub fn write_in_place(path: &Path, raw: &[u8]) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(raw)?;
    f.sync_all()
}
