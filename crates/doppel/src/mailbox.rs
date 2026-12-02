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
    /// Requests the host stopped waiting for (seq, what it was): their replies, if they come, are reported later.
    late: Vec<(u64, String)>,
    /// The request `inbox.json` holds now (its seq). Held while that file is written, by a new request and by the
    /// blanking of an answered one, so the blanking can never land on a newer request.
    current: std::sync::Arc<std::sync::Mutex<u64>>,
}

/// How often and how long the blanking of an answered request is tried again when the file could not be written
/// (someone holds it open): a minute, or until the next request, which overwrites it anyway.
const BLANK_PAUSE: Duration = Duration::from_millis(250);
const BLANK_TRIES: u32 = 240;

/// Leave nothing of the answered request `seq` in the inbox file (`doppel_proto::answered_inbox`). When the file
/// cannot be written now, it is tried again in the background until it worked, another request was written, or
/// the mailbox is gone (`Mailbox::drop`); that thread is handed back.
fn blank_answered(path: PathBuf, current: std::sync::Arc<std::sync::Mutex<u64>>, seq: u64, sent_ms: u64, pause: Duration) -> Option<std::thread::JoinHandle<()>> {
    let raw = doppel_proto::answered_inbox(seq, sent_ms);
    // True when there is nothing left to do: blanked, or the file holds a newer request.
    let once = move || {
        let cur = current.lock().unwrap_or_else(|e| e.into_inner());
        *cur != seq || write_in_place(&path, &raw).is_ok()
    };
    (!once()).then(|| {
        std::thread::spawn(move || {
            for _ in 0..BLANK_TRIES {
                std::thread::sleep(pause);
                if once() {
                    break;
                }
            }
        })
    })
}

impl Drop for Mailbox {
    /// Nothing of this mailbox is written once it is gone: a blanking still being tried would land on the request
    /// of the next session in the same folder (its own `current` starts anew). The number no request has; set
    /// while no write is under way.
    fn drop(&mut self) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = u64::MAX;
    }
}

/// How many timed-out requests are watched for a late reply.
const LATE_KEEP: usize = 8;

/// A reply file of the guest's: None while it is not there (or cannot be opened yet), else what it holds, or why
/// it is not taken (bigger than a reply ever is: a Sandbox guest can write anything into the mailbox).
fn reply_file(path: &Path) -> Option<Result<Vec<u8>, String>> {
    match doppel_proto::read_capped(path, doppel_proto::REPLY_MAX) {
        Ok(raw) => Some(Ok(raw)),
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => Some(Err(format!("bad reply: {e}"))),
        Err(_) => None,
    }
}

impl Mailbox {
    /// Empties `dir` and writes the idle inbox, which must exist before the guest starts.
    pub fn create(dir: PathBuf) -> Result<Self, String> {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join(INBOX_NAME), empty_inbox()).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(VIEW_NAME), encode_view(&View::default())).map_err(|e| e.to_string())?;
        std::fs::write(dir.join(doppel_proto::VIEW_JPEG_NAME), encode_view(&View::default())).map_err(|e| e.to_string())?;
        for jpeg in [false, true] {
            for i in 0..doppel_proto::VIEWER_SLOTS {
                std::fs::write(dir.join(doppel_proto::viewer_slot(jpeg, i)), encode_view(&View::default())).map_err(|e| e.to_string())?;
            }
        }
        std::fs::write(dir.join(CTL_NAME), encode_control(&Control::default())?).map_err(|e| e.to_string())?;
        Ok(Mailbox { dir, seq: 0, late: Vec::new(), current: Default::default() })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// One request at a time (the caller holds the session lock).
    /// Err starting with "no reply" when `deadline` passes, also when it passed before anything was sent.
    pub async fn request(&mut self, action: Action, deadline: Instant) -> Result<Response, String> {
        if Instant::now() >= deadline {
            return Err("no reply from the agent desktop: the time was up before the request was sent".into());
        }
        self.collect_late();
        // Only actions that change something are worth a late note; a look that came too late is just dropped.
        let looks = matches!(
            action,
            Action::Ping
                | Action::Screenshot { .. }
                | Action::ListWindows
                | Action::UiTree { .. }
                | Action::ClipboardGet
                | Action::WaitIdle { .. }
                | Action::HandOff { reason: None, cancel: false, .. }
        );
        let what = serde_json::to_value(&action).ok().and_then(|v| v.get("action")?.as_str().map(str::to_string)).unwrap_or_default();
        self.seq += 1;
        let expires_ms = doppel_proto::now_ms() + deadline.saturating_duration_since(Instant::now()).as_millis() as u64;
        let raw = encode_inbox(&Request { seq: self.seq, expires_ms, action })?;
        let sent_ms = doppel_proto::now_ms();
        {
            let mut cur = self.current.lock().unwrap_or_else(|e| e.into_inner());
            write_in_place(&self.dir.join(INBOX_NAME), &raw).map_err(|e| format!("inbox: {e}"))?;
            *cur = self.seq;
        }
        let res = self.dir.join(response_name(self.seq));
        loop {
            if let Some(read) = reply_file(&res) {
                let _ = std::fs::remove_file(&res);
                // The guest has read this request (the reply is to it, whatever it is worth): what it carried (a
                // text to type, a value for a box) does not stay in the file until the next request.
                blank_answered(self.dir.join(INBOX_NAME), self.current.clone(), self.seq, sent_ms, BLANK_PAUSE);
                let r: Response = serde_json::from_slice(&read?).map_err(|e| format!("bad reply: {e}"))?;
                if r.seq != self.seq {
                    return Err(format!("reply {} does not match request {}", r.seq, self.seq));
                }
                // What the person did while they had the desktop (the guest repeats it until the agent acted). Also
                // from a reply that came too late: the guest may have counted that request as the agent acting.
                if let Some(n) = r.data.get("person").and_then(|n| n.as_str()) {
                    push_note_once(n.to_string());
                }
                if Instant::now() > deadline {
                    let how = if r.ok { "it did run".to_string() } else { format!("it failed: {}", r.error.unwrap_or_default()) };
                    return Err(format!("late reply: the answer came after the time limit; {how}"));
                }
                return if r.ok { Ok(r) } else { Err(r.error.unwrap_or_else(|| "guest error".into())) };
            }
            if Instant::now() > deadline {
                // Not blanked: a guest that has not read it yet would take the record left in its place (a number
                // it has not done, no action) for a bad request and answer it, and that answer would be reported
                // as the action ending late with an error. The guest does not start it any more (`expires_ms`).
                if looks {
                    return Err("no reply from the agent desktop in time".into());
                }
                self.late.push((self.seq, what));
                if self.late.len() > LATE_KEEP {
                    self.late.remove(0);
                }
                return Err(format!(
                    "no reply from the agent desktop in time: the {} may still happen or may have happened; look before \
                     doing it again (a later reply is reported with your next call)",
                    self.late.last().map_or("request", |(_, w)| w.as_str())
                ));
            }
            tokio::time::sleep(Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now()))).await;
        }
    }

    /// Replies that came for requests the host had stopped waiting for, turned into notes for the next tool result.
    fn collect_late(&mut self) {
        let dir = self.dir.clone();
        self.late.retain(|(seq, what)| {
            let path = dir.join(response_name(*seq));
            let Some(read) = reply_file(&path) else { return true };
            let _ = std::fs::remove_file(&path);
            let reply = read.and_then(|raw| serde_json::from_slice::<Response>(&raw).map_err(|e| e.to_string()));
            // The note about the person's turn came with this reply and with no other (the guest stops repeating
            // it once the agent acted): it is passed on with the late notice.
            if let Some(n) = reply.as_ref().ok().and_then(|r| r.data.get("person")).and_then(|n| n.as_str()) {
                push_note_once(n.to_string());
            }
            let note = match reply {
                Ok(r) if r.ok => format!("the earlier {what} that timed out did run, late"),
                // An error that comes late may follow input that was already sent (a box that took the text and then
                // held something else): it says how it ended, not that nothing happened.
                Ok(r) => format!("the earlier {what} that timed out ended late with an error (look before doing it again): {}", r.error.unwrap_or_default()),
                Err(_) => format!("the earlier {what} that timed out sent an unreadable reply"),
            };
            push_note(note);
            false
        });
    }

    pub fn take_file(&self, name: &str) -> Result<Vec<u8>, String> {
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(format!("unexpected file name from guest: {name}"));
        }
        let path = self.dir.join(name);
        // A picture from the agent desktop: read up to a limit, and gone from the mailbox either way.
        let bytes = doppel_proto::read_capped(&path, doppel_proto::PICTURE_MAX).map_err(|e| format!("{name}: {e}"));
        let _ = std::fs::remove_file(&path);
        bytes
    }

    /// Remove what showed the agent desktop, once its guest is gone: a Sandbox's mailbox stays on the host until
    /// the next start, and its last frames may show what the person brought up while they had control (a recovery
    /// code). See `shows_the_desktop`.
    pub fn forget_screen(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        for e in entries.flatten() {
            if e.file_name().to_str().is_some_and(shows_the_desktop) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// A file of the guest's that shows what is on its desktop: a frame for the viewers and what announces it (window
/// titles, where the caret is), a screenshot or a reply not taken (a tree of the windows, the clipboard's text), or one
/// of these still being written. Only these names: anything else in the folder is left as it is.
fn shows_the_desktop(name: &str) -> bool {
    let n = name.strip_prefix(".tmp-").unwrap_or(name);
    let numbered = |prefix: &str, ext: &str| {
        n.strip_prefix(prefix).and_then(|r| r.strip_suffix(ext)).is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    };
    numbered("live-", ".six")
        || numbered("live-", ".jpg")
        || numbered("shot-", ".jpg")
        || numbered("res-", ".json")
        || n == doppel_proto::LIVE_META_NAME
        || n == doppel_proto::LIVE_JPEG_META_NAME
}

static NOTES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// A note the guest may repeat over several replies of one tool call: once is enough.
fn push_note_once(note: String) {
    let mut notes = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    if !notes.contains(&note) {
        notes.push(note);
    }
}

fn push_note(note: String) {
    NOTES.lock().unwrap_or_else(|e| e.into_inner()).push(note);
}

/// Notes about late replies, for the tool result being built now (each is given out once).
pub fn take_notes() -> Vec<String> {
    std::mem::take(&mut *NOTES.lock().unwrap_or_else(|e| e.into_inner()))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_showed_the_desktop_is_forgotten() {
        let dir = std::env::temp_dir().join(format!("doppel-forget-{}", std::process::id()));
        let mailbox = Mailbox::create(dir.clone()).unwrap();
        let gone = [
            doppel_proto::live_file(7, false),
            doppel_proto::live_file(8, true),
            ".tmp-".to_string() + &doppel_proto::live_file(9, true),
            doppel_proto::LIVE_META_NAME.into(),
            doppel_proto::LIVE_JPEG_META_NAME.into(),
            doppel_proto::shot_name(3),
            response_name(4),
            ".tmp-".to_string() + &response_name(5),
        ];
        let kept = ["live-notes.jpg", "shot-1.png", "res-.json", "report.txt", "live.json.bak", INBOX_NAME, VIEW_NAME, CTL_NAME];
        for n in gone.iter().map(String::as_str).chain(kept) {
            std::fs::write(dir.join(n), "x").unwrap();
        }
        std::fs::create_dir(dir.join("results")).unwrap();
        mailbox.forget_screen();
        for n in &gone {
            assert!(!dir.join(n).exists(), "{n}");
        }
        for n in kept.into_iter().chain(["results"]) {
            assert!(dir.join(n).exists(), "{n}");
        }
        drop(mailbox);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answered_request_is_blanked_also_when_the_file_was_held() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::{Arc, Mutex};
        let path = std::env::temp_dir().join(format!("doppel-blank-{}.json", std::process::id()));
        let secret = doppel_proto::encode_inbox(&doppel_proto::Request { seq: 3, expires_ms: 0, action: Action::SetValue { target: "@1.1".into(), value: "hunter2".into() } }).unwrap();
        let holds = |what: &str| std::fs::read_to_string(&path).unwrap().contains(what);
        // Written at once when nobody holds the file.
        std::fs::write(&path, &secret).unwrap();
        blank_answered(path.clone(), Arc::new(Mutex::new(3)), 3, 1_000, Duration::from_millis(20));
        assert!(!holds("hunter2") && holds(r#""seq":3,"sent_ms":1000"#));
        // Held open by someone who lets nobody write: tried again until it is let go.
        std::fs::write(&path, &secret).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(&path).unwrap();
        let tries = blank_answered(path.clone(), Arc::new(Mutex::new(3)), 3, 1_000, Duration::from_millis(20));
        assert!(holds("hunter2"), "could not be written yet");
        drop(held);
        // Until the thread is done, not until the text is gone: it still has the file open for a moment after
        // writing (the next step, which lets nobody write, failed on that once in a while).
        tries.expect("tried again in the background").join().unwrap();
        assert!(!holds("hunter2"), "blanked once the file was free");
        // A newer request written meanwhile is never blanked: neither at once nor by the tries in the background.
        let newer = doppel_proto::encode_inbox(&doppel_proto::Request { seq: 4, expires_ms: 0, action: Action::Key { keys: "ctrl+end".into() } }).unwrap();
        std::fs::write(&path, &newer).unwrap();
        blank_answered(path.clone(), Arc::new(Mutex::new(4)), 3, 1_000, Duration::from_millis(20));
        let current = Arc::new(Mutex::new(3));
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(&path).unwrap();
        let tries = blank_answered(path.clone(), current.clone(), 3, 1_000, Duration::from_millis(20));
        *current.lock().unwrap() = 4; // the next request went out
        drop(held);
        tries.unwrap().join().unwrap();
        assert!(holds("ctrl+end"));
        let _ = std::fs::remove_file(&path);
    }

    /// A session ends while the blanking of its last request is still being tried; the next session's mailbox is
    /// the same folder. Its first request must not be written over.
    #[test]
    fn a_mailbox_that_is_gone_blanks_nothing_any_more() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("doppel-gone-{}", std::process::id()));
        let old = Mailbox::create(dir.clone()).unwrap();
        let inbox = dir.join(INBOX_NAME);
        *old.current.lock().unwrap() = 3;
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(&inbox).unwrap();
        let tries = blank_answered(inbox.clone(), old.current.clone(), 3, 1_000, Duration::from_millis(20));
        drop(old);
        drop(held);
        let first = doppel_proto::encode_inbox(&doppel_proto::Request { seq: 1, expires_ms: 0, action: Action::Key { keys: "ctrl+end".into() } }).unwrap();
        std::fs::write(&inbox, &first).unwrap();
        tries.unwrap().join().unwrap();
        assert!(std::fs::read_to_string(&inbox).unwrap().contains("ctrl+end"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a request carried is out of the inbox also when its reply is not one. Not when none came in time:
    /// the guest may not have read it yet (see `request`).
    #[tokio::test]
    async fn a_request_with_a_bad_reply_is_blanked_too() {
        let dir = std::env::temp_dir().join(format!("doppel-noreply-{}", std::process::id()));
        let mut mb = Mailbox::create(dir.clone()).unwrap();
        let secret = || Action::SetValue { target: "@1.1".into(), value: "hunter2".into() };
        let inbox = || std::fs::read_to_string(dir.join(INBOX_NAME)).unwrap();
        std::fs::write(dir.join(response_name(1)), "not a reply").unwrap();
        let e = mb.request(secret(), Instant::now() + Duration::from_secs(2)).await.unwrap_err();
        assert!(e.starts_with("bad reply"), "{e}");
        assert!(!inbox().contains("hunter2") && inbox().contains(r#""seq":1"#), "{}", inbox());
        let e = mb.request(secret(), Instant::now() + Duration::from_millis(30)).await.unwrap_err();
        assert!(e.starts_with("no reply"), "{e}");
        assert!(inbox().contains(r#""seq":2"#) && inbox().contains(r#""action":"set_value""#), "{}", inbox());
        // No take_notes here: the notes are the whole process's, and another test counts its own.
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No guest: a click times out, its reply shows up afterwards, and the next request turns it into a note.
    #[tokio::test]
    async fn a_late_reply_becomes_a_note_on_the_next_call() {
        let dir = std::env::temp_dir().join(format!("doppel-late-{}", std::process::id()));
        let mut mb = Mailbox::create(dir.clone()).unwrap();
        let click = Action::Click { x: 1, y: 2, button: doppel_proto::Button::Left, double: false, second: false };
        let e = mb.request(click, Instant::now() + Duration::from_millis(30)).await.unwrap_err();
        assert!(e.starts_with("no reply") && e.contains("click may still happen"), "{e}");
        let _ = take_notes();
        std::fs::write(dir.join(response_name(1)), r#"{"seq":1,"ok":true}"#).unwrap();
        let _ = mb.request(Action::ListWindows, Instant::now() + Duration::from_millis(30)).await;
        assert_eq!(take_notes(), vec!["the earlier click that timed out did run, late".to_string()]);
        // The note about the person's turn that came with a late reply is not lost.
        let click = Action::Click { x: 1, y: 2, button: doppel_proto::Button::Left, double: false, second: false };
        let _ = mb.request(click, Instant::now() + Duration::from_millis(30)).await;
        let _ = take_notes();
        std::fs::write(dir.join(response_name(3)), r#"{"seq":3,"ok":true,"data":{"person":"the person had control"}}"#).unwrap();
        let _ = mb.request(Action::ListWindows, Instant::now() + Duration::from_millis(30)).await;
        assert_eq!(take_notes(), vec!["the person had control".to_string(), "the earlier click that timed out did run, late".to_string()]);
        // A look that timed out is not reported later.
        std::fs::write(dir.join(response_name(4)), r#"{"seq":4,"ok":true}"#).unwrap();
        let _ = mb.request(Action::ListWindows, Instant::now() + Duration::from_millis(30)).await;
        assert!(take_notes().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
